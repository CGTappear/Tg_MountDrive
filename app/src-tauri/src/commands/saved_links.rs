//! Read-only, paginated Saved Messages links. Page previews are not files:
//! The optional local post index stays separate from the file inventory and media cache.
mod index;
use super::{flood::Operation, utils::map_error, TelegramState};
use crate::workspace::{envelope_cache::suspected_envelope, AccountGuard};
use base64::{engine::general_purpose::STANDARD, Engine};
use grammers_client::types::{Downloadable, Photo};
use grammers_tl_types::{
    enums::{self, messages::Messages, MessageEntity, MessageMedia, WebPage},
    functions::messages::Search,
    types,
};
use serde::Serialize;
use std::{collections::HashSet, io::Cursor, time::Duration};
use tauri::{AppHandle, Manager};

const PAGE_SIZE: usize = 30;
const OFFLINE: &str = "SAVED_LINKS_OFFLINE";
const UNAVAILABLE: &str = "SAVED_LINKS_UNAVAILABLE";
const INVALID_CURSOR: &str = "SAVED_LINKS_INVALID_CURSOR";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedLinksPage {
    items: Vec<SavedLink>,
    next_before_id: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedLink {
    message_id: i32,
    created_at: i32,
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album: Option<String>,
    url: String,
    title: Option<String>,
    thumbnail: Option<String>,
    source: &'static str,
}

#[tauri::command]
pub(crate) async fn cmd_list_saved_links(
    app: AppHandle,
    owner_id: String,
    before_id: Option<i32>,
) -> Result<SavedLinksPage, String> {
    let root = app.path().app_data_dir().map_err(|_| UNAVAILABLE)?;
    let account = AccountGuard::open(&root, Some(&owner_id))?;
    // Avoid embedding Telegram request state in the shared WebView dispatcher.
    Box::pin(list(&app, &account, before_id, false)).await
}

async fn list(
    app: &AppHandle,
    account: &AccountGuard,
    before_id: Option<i32>,
    feed: bool,
) -> Result<SavedLinksPage, String> {
    if before_id.is_some_and(|id| id <= 0) {
        return Err(INVALID_CURSOR.into());
    }
    let state = app.state::<TelegramState>();
    state
        .wait_for_operation(account, Operation::General, "", false)
        .await?;
    // Ask Telegram for exactly one page plus a lookahead. PeerSelf cannot be
    // redirected to a channel, other account or global search by UI arguments.
    let request = Search {
        peer: enums::InputPeer::PeerSelf,
        q: String::new(),
        from_id: None,
        saved_peer_id: None,
        saved_reaction: None,
        top_msg_id: None,
        filter: if feed {
            enums::MessagesFilter::InputMessagesFilterEmpty
        } else {
            enums::MessagesFilter::InputMessagesFilterUrl
        },
        min_date: 0,
        max_date: 0,
        offset_id: before_id.unwrap_or_default(),
        add_offset: 0,
        limit: (PAGE_SIZE + 1) as i32,
        max_id: 0,
        min_id: 0,
        hash: 0,
    };
    let reply = tokio::select! {
        _ = account.replaced() => return Err("ACCOUNT_CHANGED: Reopen Saved Messages".into()),
        response = tokio::time::timeout(Duration::from_secs(30), request_page(app, account, request)) => {
            response.map_err(|_| OFFLINE)?
        }
    };
    account.validate()?;
    let result = state
        .finish_operation(account, Operation::General, reply)
        .await
        .map_err(|error| {
            if error == super::flood::DEFERRED || error == OFFLINE || error.starts_with("ACCOUNT_")
            {
                error
            } else {
                UNAVAILABLE.into()
            }
        })?;
    let mut items = Vec::new();
    let mut previous = before_id;
    let (rows, partial) = match result {
        Messages::Messages(page) => (page.messages, false),
        Messages::Slice(page) => {
            // Telegram can return fewer than the requested number even when
            // the search has more matches. Do not abandon a shortened slice.
            let consumed =
                page.offset_id_offset.unwrap_or_default().max(0) as usize + page.messages.len();
            let more = page.inexact || consumed < page.count.max(0) as usize;
            (page.messages, more)
        }
        Messages::ChannelMessages(_) | Messages::NotModified(_) => return Err(UNAVAILABLE.into()),
    };
    if partial && rows.is_empty() {
        // An inconclusive reply must not erase the remaining cached history.
        return Err(UNAVAILABLE.into());
    }
    let more = rows.len() > PAGE_SIZE || (partial && rows.last().is_some_and(|last| last.id() > 1));
    for row in rows.into_iter().take(PAGE_SIZE) {
        let id = row.id();
        if id <= 0 || previous.is_some_and(|prior| id >= prior) {
            return Err(INVALID_CURSOR.into());
        }
        // Advance over all examined messages, including unsupported entities.
        previous = Some(id);
        if let enums::Message::Message(message) = row {
            if matches!(&message.peer_id, enums::Peer::User(peer) if peer.user_id == account.owner)
            {
                append_message(&message, &mut items, feed);
            }
        }
    }
    account.validate()?;
    Ok(SavedLinksPage {
        items,
        next_before_id: if more { previous } else { None },
    })
}

async fn request_page(
    app: &AppHandle,
    account: &AccountGuard,
    request: Search,
) -> Result<Messages, String> {
    #[cfg(feature = "native-e2e")]
    if let Some(remote) = app.try_state::<crate::native_e2e::saved_links::SearchFixture>() {
        return remote.search(&request);
    }
    let state = app.state::<TelegramState>();
    let client = state.client.lock().await.clone().ok_or(OFFLINE)?;
    account.validate_client(&client).await?;
    state
        .wait_for_operation(account, Operation::General, "", false)
        .await?;
    if matches!(
        request.filter,
        enums::MessagesFilter::InputMessagesFilterEmpty
    ) {
        return client
            .invoke(&grammers_tl_types::functions::messages::GetHistory {
                peer: request.peer,
                offset_id: request.offset_id,
                offset_date: 0,
                add_offset: 0,
                limit: request.limit,
                max_id: 0,
                min_id: 0,
                hash: 0,
            })
            .await
            .map_err(map_error);
    }
    client.invoke(&request).await.map_err(map_error)
}

fn web_address(value: &str, allow_bare: bool) -> Option<String> {
    if value.is_empty()
        || value.len() > 4096
        || value.contains('\\')
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = if value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    }) {
        reqwest::Url::parse(value).ok()?
    } else if allow_bare {
        // Only a Telegram URL entity may supply a bare domain. Never guess a
        // destination from arbitrary message text or the visible link label.
        let host = value.split(['/', '?', '#']).next()?;
        if !host.contains('.') || host.contains([':', '@']) {
            return None;
        }
        reqwest::Url::parse(&format!("https://{value}")).ok()?
    } else {
        return None;
    };
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url.into())
}

fn display_title(value: &str) -> Option<String> {
    let title: String = value
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(200)
        .collect();
    (!title.is_empty()).then_some(title)
}

// Use only Telegram's tiny embedded JPEGs. The grammers Downloadable::to_data
// API expands stripped thumbnails locally and never issues a network request.
fn inline_thumbnail(photo: &enums::Photo) -> Option<String> {
    const MAX_BYTES: usize = 12 * 1024;
    Photo::from_raw(photo.clone())
        .thumbs()
        .into_iter()
        .find_map(|size| {
            if size.size() > MAX_BYTES {
                return None;
            }
            let data = size.to_data()?;
            if !data.starts_with(&[0xff, 0xd8]) || !data.ends_with(&[0xff, 0xd9]) {
                return None;
            }
            let (w, h) =
                image::ImageReader::with_format(Cursor::new(&data), image::ImageFormat::Jpeg)
                    .into_dimensions()
                    .ok()?;
            if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
                return None;
            }
            Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(data)))
        })
}

fn caption_kind(media: &Option<MessageMedia>, caption: &str) -> Option<&'static str> {
    match media {
        None | Some(MessageMedia::Empty | MessageMedia::WebPage(_)) => Some("message"),
        Some(MessageMedia::Photo(p)) if p.ttl_seconds.is_none() && !p.spoiler => Some("caption"),
        Some(MessageMedia::Document(doc)) if doc.ttl_seconds.is_none() && !doc.spoiler => {
            let enums::Document::Document(doc) = doc.document.as_ref()? else {
                return None;
            };
            let name = doc
                .attributes
                .iter()
                .find_map(|attr| match attr {
                    enums::DocumentAttribute::Filename(a) => Some(a.file_name.as_str()),
                    _ => None,
                })
                .unwrap_or_default();
            if suspected_envelope(name, caption)
                || crate::multipart::classify(name, caption) != crate::multipart::Kind::Ordinary
            {
                return None;
            }
            Some("caption")
        }
        _ => None,
    }
}

// Telegram offsets count UTF-16 code units. Keep named link labels in context,
// but leave literal URLs (including query strings) to the destination controls.
fn post_body(message: &types::Message) -> Option<String> {
    let mut text: Vec<u16> = message.message.encode_utf16().collect();
    for entity in message.entities.iter().flatten() {
        if let MessageEntity::Url(url) = entity {
            let start = usize::try_from(url.offset).ok()?;
            let length = usize::try_from(url.length).ok()?;
            text.get_mut(start..start.checked_add(length)?)?.fill(32);
        }
    }
    let body = String::from_utf16(&text).ok()?;
    let body: String = body
        .trim()
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    (!body.is_empty()).then_some(body)
}

fn append_message(message: &types::Message, items: &mut Vec<SavedLink>, feed: bool) {
    // A manually chosen preview can reveal a concealed URL even when its
    // label lies outside the spoiler range. Links has no reveal interaction.
    if message.noforwards
        || message.ttl_period.is_some()
        || message
            .restriction_reason
            .as_ref()
            .is_some_and(|reasons| !reasons.is_empty())
        || message.entities.as_ref().is_some_and(|entities| {
            entities
                .iter()
                .any(|entity| matches!(entity, MessageEntity::Spoiler(_)))
        })
    {
        return;
    }
    let Some(source) = caption_kind(&message.media, &message.message) else {
        return;
    };
    let filename = if feed {
        match &message.media {
            Some(MessageMedia::Photo(_)) => Some("Photo.jpg".to_owned()),
            Some(MessageMedia::Document(media)) => match media.document.as_ref() {
                Some(enums::Document::Document(doc)) => Some(
                    doc.attributes
                        .iter()
                        .find_map(|attr| match attr {
                            enums::DocumentAttribute::Filename(a) => Some(a.file_name.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| doc.mime_type.clone()),
                ),
                _ => None,
            },
            _ => None,
        }
    } else {
        None
    };
    let album = message.grouped_id.filter(|_| feed).map(|id| id.to_string());
    // Send the shared post content only once, on the first accepted link.
    let mut first = true;
    let mut seen = HashSet::new();
    let mut push =
        |address: &str, title: Option<&str>, photo: Option<&enums::Photo>, source, bare| {
            let Some(url) = web_address(address, bare) else {
                return;
            };
            if seen.insert(url.clone()) {
                let body = if first { post_body(message) } else { None };
                let thumbnail = if first {
                    match &message.media {
                        Some(MessageMedia::Photo(media)) => media.photo.as_ref(),
                        _ => photo,
                    }
                    .and_then(inline_thumbnail)
                } else {
                    None
                };
                first = false;
                items.push(SavedLink {
                    filename: filename.clone(),
                    album: album.clone(),
                    body,
                    message_id: message.id,
                    created_at: message.date,
                    url,
                    title: title.and_then(display_title),
                    thumbnail,
                    source,
                });
            }
        };
    // The preview URL may be manually chosen. Prefer its metadata when the
    // same destination also occurs in text, but keep every distinct target.
    if let Some(MessageMedia::WebPage(media)) = &message.media {
        match &media.webpage {
            WebPage::Page(page) => push(
                &page.url,
                page.title.as_deref(),
                page.photo.as_ref(),
                "preview",
                false,
            ),
            WebPage::Pending(page) => {
                if let Some(url) = &page.url {
                    push(url, None, None, "preview", false)
                }
            }
            WebPage::Empty(page) => {
                if let Some(url) = &page.url {
                    push(url, None, None, "preview", false)
                }
            }
            WebPage::NotModified(_) => (),
        }
    }
    let entities = message.entities.as_deref().unwrap_or_default();
    let utf16: Vec<u16> = message.message.encode_utf16().collect();
    for entity in entities {
        let (start, len, target) = match entity {
            MessageEntity::Url(e) => (e.offset, e.length, None),
            MessageEntity::TextUrl(e) => (e.offset, e.length, Some(e.url.as_str())),
            _ => continue,
        };
        if start < 0 || len <= 0 {
            continue;
        }
        let Some(range) = utf16.get(start as usize..start as usize + len as usize) else {
            continue;
        };
        // Reject invalid ranges, including a boundary that splits a surrogate pair.
        let Ok(text) = String::from_utf16(range) else {
            continue;
        };
        if let Some(url) = target {
            push(url, Some(&text), None, source, false);
        } else {
            push(&text, None, None, source, true);
        }
    }
    if first && feed {
        let body = post_body(message);
        if body.is_some() || filename.is_some() {
            let thumbnail = match &message.media {
                Some(MessageMedia::Photo(p)) => p.photo.as_ref().and_then(inline_thumbnail),
                _ => None,
            };
            items.push(SavedLink {
                message_id: message.id,
                created_at: message.date,
                body,
                filename,
                album,
                thumbnail,
                source,
                url: String::new(),
                title: None,
            });
        }
    }
}

async fn indexed<T: Send + 'static>(
    account: &AccountGuard,
    write: bool,
    action: impl FnOnce(&sqlite::Connection) -> Result<T, Box<dyn std::error::Error>> + Send + 'static,
) -> Result<T, String> {
    let scope = account.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        scope.validate()?;
        let store = crate::workspace::store::Store::open(&scope.root, scope.owner)?;
        let run = || action(&store.db).map_err(|_| UNAVAILABLE.to_string());
        if write {
            scope.commit(|| store.transaction(run))
        } else {
            run()
        }
    })
    .await
    .map_err(|_| UNAVAILABLE)?;
    account.validate()?;
    value
}

#[tauri::command]
pub(crate) async fn cmd_saved_post_index(
    app: AppHandle,
    owner_id: String,
    action: String,
    query: Option<String>,
    before_id: Option<i32>,
) -> Result<serde_json::Value, String> {
    let root = app.path().app_data_dir().map_err(|_| UNAVAILABLE)?;
    let account = AccountGuard::open(&root, Some(&owner_id))?;
    let status = match action.as_str() {
        "summaries" => {
            let ids: Vec<i32> = serde_json::from_str(query.as_deref().unwrap_or("[]"))
                .map_err(|_| INVALID_CURSOR)?;
            if ids.len() > 512 {
                return Err(INVALID_CURSOR.into());
            }
            return indexed(&account, false, move |db| index::summaries(db, &ids)).await;
        }
        "feed" | "one" => {
            let single = action == "one";
            let id = before_id.unwrap_or_default();
            if single && id <= 0 {
                return Err(INVALID_CURSOR.into());
            }
            if single {
                if let Ok(Some(value)) =
                    indexed(&account, false, move |db| index::one(db, id)).await
                {
                    return Ok(value);
                }
            }
            let cursor = if single {
                id.checked_add(11)
            } else {
                before_id
            };
            let mut page = Box::pin(list(&app, &account, cursor, true)).await?;
            if single {
                let album = page
                    .items
                    .iter()
                    .find(|item| item.message_id == id)
                    .and_then(|item| item.album.clone());
                page.items.retain(|item| {
                    item.message_id == id || (album.is_some() && item.album == album)
                });
                page.next_before_id = None;
            }
            return serde_json::to_value(page).map_err(|_| UNAVAILABLE.to_string());
        }
        "search" | "searchFeed" => {
            return indexed(&account, false, move |db| {
                index::search(
                    db,
                    query.as_deref().unwrap_or_default(),
                    before_id,
                    action == "searchFeed",
                )
            })
            .await;
        }
        "status" => indexed(&account, false, index::status).await?,
        "enable" | "enableFeed" | "clear" => {
            indexed(&account, true, move |db| {
                index::status(db)?;
                index::change(db, &action)?;
                index::status(db)
            })
            .await?
        }
        "recent" | "step" => {
            let recent = action == "recent";
            let prior = indexed(&account, false, index::status)
                .await?
                .ok_or(UNAVAILABLE)?;
            let page = Box::pin(list(&app, &account, prior.cursor, prior.feed)).await?;
            indexed(&account, true, move |db| {
                index::apply(db, &prior, &page, recent)?;
                index::status(db)
            })
            .await?
        }
        _ => return Err(UNAVAILABLE.into()),
    };
    serde_json::to_value(status).map_err(|_| UNAVAILABLE.to_string())
}
