//! One workspace database per verified account. Posts are keyed by message, not URL.
use super::{SavedLinksPage, PAGE_SIZE};
use serde::Serialize;
use sqlite::{Connection, State};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    revision: String,
    pub(super) feed: bool,
    pub(super) cursor: Option<i32>,
    complete: bool,
    count: i64,
}

pub(super) fn status(db: &Connection) -> Result<Option<Status>> {
    // Count and reconcile IDs using a compact covering index without reading thumbnails.
    db.execute(
        "CREATE TABLE IF NOT EXISTS saved_post_state(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), revision TEXT NOT NULL,
        cursor INTEGER, complete INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS saved_posts(
        id INTEGER PRIMARY KEY, searchable TEXT NOT NULL, payload TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS saved_post_ids ON saved_posts(id);",
    )?;
    let mut s = db.prepare(
        "SELECT revision,cursor,complete,(SELECT count(*) FROM saved_posts)
        FROM saved_post_state WHERE singleton=1",
    )?;
    if s.next()? != State::Row {
        return Ok(None);
    }
    Ok(Some(Status {
        // Older indexes only consented to posts with links.
        feed: s.read::<String, _>(0)?.starts_with("feed:"),
        revision: s.read(0)?,
        cursor: s.read::<Option<i64>, _>(1)?.map(|v| v as i32),
        complete: s.read::<i64, _>(2)? != 0,
        count: s.read(3)?,
    }))
}

pub(super) fn change(db: &Connection, action: &str) -> Result<()> {
    if action == "enableFeed" {
        let mut s = db.prepare("INSERT OR REPLACE INTO saved_post_state VALUES(1,?,NULL,0)")?;
        s.bind((1, format!("feed:{}", uuid::Uuid::new_v4()).as_str()))?;
        s.next()?;
    } else if action == "enable" {
        let mut s = db.prepare("INSERT OR IGNORE INTO saved_post_state VALUES(1,?,NULL,0)")?;
        s.bind((1, uuid::Uuid::new_v4().to_string().as_str()))?;
        s.next()?;
    } else {
        db.execute("DELETE FROM saved_post_state; DELETE FROM saved_posts;")?;
    }
    Ok(())
}

// Called inside a single IMMEDIATE transaction. A stale response must never
// resurrect a cleared index or move a newer checkpoint backwards.
pub(super) fn apply(
    db: &Connection,
    prior: &Status,
    page: &SavedLinksPage,
    recent: bool,
) -> Result<()> {
    if status(db)?.is_none_or(|current| current.revision != prior.revision) {
        return Err("Stale sync".into());
    }
    let mut groups = BTreeMap::new();
    for link in &page.items {
        groups
            .entry(link.message_id)
            .or_insert_with(Vec::new)
            .push(link);
    }
    // Only reconcile the interval actually covered by this Telegram response.
    let mut ids = db.prepare("SELECT id FROM saved_posts WHERE id>=? AND id<?")?;
    ids.bind((1, i64::from(page.next_before_id.unwrap_or(1))))?;
    ids.bind((2, prior.cursor.map(i64::from).unwrap_or(i64::MAX)))?;
    let mut removed = vec![];
    let mut overlap = false;
    while ids.next()? == State::Row {
        let id = ids.read::<i64, _>(0)?;
        if groups.contains_key(&(id as i32)) {
            overlap = true;
        } else {
            removed.push(id);
        }
    }
    for id in removed {
        let mut delete = db.prepare("DELETE FROM saved_posts WHERE id=?")?;
        delete.bind((1, id))?;
        delete.next()?;
    }
    for (id, links) in groups {
        let mut text = String::new();
        for link in &links {
            for field in [
                link.filename.as_deref(),
                link.body.as_deref(),
                link.title.as_deref(),
                Some(link.url.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                text.push_str(field);
                text.push('\n');
            }
        }
        let mut put = db.prepare(
            "INSERT INTO saved_posts VALUES(?,?,?)
            ON CONFLICT(id) DO UPDATE SET searchable=excluded.searchable,payload=excluded.payload
            WHERE saved_posts.payload<>excluded.payload",
        )?;
        put.bind((1, i64::from(id)))?;
        put.bind((2, text.to_lowercase().as_str()))?;
        put.bind((3, serde_json::to_string(&links)?.as_str()))?;
        put.next()?;
    }
    // On opening an already complete index, stop once new history meets
    // a known post. An explicit Sync always revisits the entire history.
    let next = if recent && overlap {
        None
    } else {
        page.next_before_id
    };
    let mut advance =
        db.prepare("UPDATE saved_post_state SET revision=?,cursor=?,complete=? WHERE singleton=1")?;
    let prefix = if prior.feed { "feed:" } else { "" };
    advance.bind((1, format!("{prefix}{}", uuid::Uuid::new_v4()).as_str()))?;
    advance.bind((2, next.map(i64::from)))?;
    advance.bind((3, i64::from(next.is_none())))?;
    advance.next()?;
    Ok(())
}

pub(super) fn search(
    db: &Connection,
    term: &str,
    before: Option<i32>,
    feed: bool,
) -> Result<serde_json::Value> {
    let mut s = db.prepare(
        "SELECT id,payload FROM saved_posts
        WHERE id<? AND (?='' OR instr(searchable,?)>0) AND (? OR json_extract(payload,'$[0].url')<>'') ORDER BY id DESC LIMIT ?",
    )?;
    let term = term.trim().to_lowercase();
    s.bind((1, before.map(i64::from).unwrap_or(i64::MAX)))?;
    s.bind((2, term.as_str()))?;
    s.bind((3, term.as_str()))?;
    s.bind((4, i64::from(feed)))?;
    s.bind((5, (PAGE_SIZE + 1) as i64))?;
    let mut items = Vec::new();
    let mut last = None;
    let mut next = None;
    for n in 0..=PAGE_SIZE {
        if s.next()? != State::Row {
            break;
        }
        if n == PAGE_SIZE {
            next = last;
            break;
        }
        last = Some(s.read::<i64, _>(0)?);
        items.extend(serde_json::from_str::<Vec<serde_json::Value>>(
            &s.read::<String, _>(1)?,
        )?);
    }
    Ok(serde_json::json!({"items":items,"nextBeforeId":next}))
}

pub(super) fn one(db: &Connection, id: i32) -> Result<Option<serde_json::Value>> {
    if status(db)?.is_none() {
        return Ok(None);
    }
    let mut s = db.prepare("SELECT payload FROM saved_posts WHERE id=?1 OR id BETWEEN ?1-20 AND ?1+20
        AND json_extract(payload,'$[0].album')=(SELECT json_extract(payload,'$[0].album') FROM saved_posts WHERE id=?1)
        ORDER BY id DESC")?;
    s.bind((1, i64::from(id)))?;
    let mut items = Vec::new();
    while s.next()? == State::Row {
        items.extend(serde_json::from_str::<Vec<serde_json::Value>>(
            &s.read::<String, _>(0)?,
        )?);
    }
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::json!({"items":items,"nextBeforeId":null})))
}

pub(super) fn summaries(db: &Connection, ids: &[i32]) -> Result<serde_json::Value> {
    if status(db)?.is_none() {
        return Ok(serde_json::Value::Null);
    }
    let mut s = db.prepare(
        "SELECT id,substr(coalesce(json_extract(payload,'$[0].body'),
        json_extract(payload,'$[0].title'),''),1,180) FROM saved_posts
        WHERE id IN (SELECT value FROM json_each(?))",
    )?;
    s.bind((1, serde_json::to_string(ids)?.as_str()))?;
    let mut rows = Vec::new();
    while s.next()? == State::Row {
        rows.push((s.read::<i64, _>(0)?, s.read::<String, _>(1)?));
    }
    Ok(serde_json::to_value(rows)?)
}
