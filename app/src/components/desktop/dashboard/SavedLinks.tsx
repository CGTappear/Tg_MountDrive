import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { ChevronLeft, ChevronRight, Copy, ExternalLink, Link2, Loader2, RefreshCw } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { useActionScope } from '../../../hooks/useActionScope';
import { useModalFocus } from '../../../hooks/useModalFocus';
import { sanitizeDisplayName } from '../../../utils/displayName';
import { copyToClipboard } from '../../../utils/sharing';
import { Button, IconButton, SearchField } from '../../ui';
import { useSavedPostIndex } from './useSavedPostIndex';

interface SavedLink {
    messageId: number;
    body?: string | null;
    url: string;
    title: string | null;
    source: 'preview' | 'message' | 'caption';
    createdAt: number;
    thumbnail: string | null;
}

interface LinkPage {
    items: SavedLink[];
    nextBeforeId: number | null;
}

type Destination = SavedLink & { host: string; label: string };
type Failure = 'saved_links.offline' | 'activity.category_rate_limit' | 'saved_links.failed';

// Only display Telegram-supplied inline thumbnails. Even an invalid or missing
// preview must never trigger a visit to the site in the background.
function destination(item: SavedLink): Destination | null {
    try {
        const url = new URL(item.url);
        if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || !url.hostname) return null;
        const title = item.title ? sanitizeDisplayName(item.title).trim() : null;
        return {
            ...item, url: url.href, host: url.host, title,
            label: title || (url.pathname === '/' ? url.host : url.host + url.pathname),
            thumbnail: item.thumbnail?.startsWith('data:image/jpeg;base64,') ? item.thumbnail : null,
        };
    } catch {
        return null;
    }
}

function OpenLink({ link, onClose }: { link: Destination; onClose: () => void }) {
    const { t } = useTranslation();
    const panel = useRef<HTMLDivElement>(null);
    const [busy, setBusy] = useState(false);
    const capture = useActionScope(link.url);
    useModalFocus(panel, onClose);
    const open = async () => {
        const current = capture();
        if (busy || !current()) return;
        setBusy(true);
        try {
            await openUrl(link.url);
            if (current()) onClose();
        } catch {
            if (current()) {
                setBusy(false);
                toast.error(t('common.operation_failed'));
            }
        }
    };
    return (
        <div className="fixed inset-0 z-[220] flex items-center justify-center bg-black/50 p-4 backdrop-blur-sm"
            onClick={event => { if (event.target === event.currentTarget) onClose(); }}>
            <div ref={panel} role="dialog" aria-modal="true" aria-labelledby="link-heading" aria-describedby="link-destination"
                className="viewer-panel w-full max-w-md p-5 text-app-text">
                <h2 id="link-heading" className="text-lg font-semibold">{t('saved_links.confirm')}</h2>
                <div id="link-destination" className="mt-3 space-y-2">
                    {link.title && <p className="break-words text-ui text-app-text-secondary"><bdi>{link.title}</bdi></p>}
                    <p dir="ltr" className="break-all text-ui font-semibold">{link.host}</p>
                    <p dir="ltr" className="custom-scrollbar max-h-40 select-text overflow-auto break-all rounded-control border border-app-border bg-app-surface-sunken p-3 text-ui">{link.url}</p>
                </div>
                <div className="mt-5 flex justify-end gap-2">
                    <Button onClick={onClose}>{t('common.cancel')}</Button>
                    <Button variant="primary" disabled={busy} leadingIcon={<ExternalLink className="h-4 w-4" />} onClick={() => void open()}>{t('files.open')}</Button>
                </div>
            </div>
        </div>
    );
}

function LinkImage({ thumbnail }: Pick<SavedLink, 'thumbnail'>) {
    const [failed, setFailed] = useState(false);
    return (
        <div className="flex justify-center bg-app-surface-sunken text-app-accent" aria-hidden="true">
            {thumbnail && !failed
                ? <img src={thumbnail} alt="" loading="lazy" className="max-h-60 w-full object-contain" onError={() => setFailed(true)} />
                : <Link2 className="h-5 w-5" />}
        </div>
    );
}

interface SavedLinksProps {
    ownerId: string;
    connected: boolean;
    toolbar: HTMLDivElement;
    view: 'grid' | 'list';
}

export default function SavedLinks({ ownerId, connected, toolbar, view }: SavedLinksProps) {
    const index = useSavedPostIndex(ownerId, connected);
    const indexed = !!index.status;
    const [confirmClear, setConfirmClear] = useState(false);
    const grid = view === 'grid';
    const { t, i18n } = useTranslation();
    const [page, setPage] = useState<{ links: Destination[]; next: number | null } | null>(null);
    // Only the current page holds destinations. Back navigation refetches by cursor.
    const [cursors, setCursors] = useState<number[]>([]);
    const [reload, setReload] = useState(0);
    const [error, setError] = useState<Failure | null>(null);
    const [query, setQuery] = useState('');
    const [selected, setSelected] = useState<Destination | null>(null);
    const capture = useActionScope(ownerId);
    const date = useMemo(() => new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium' }), [i18n.language]);
    const beforeId = cursors[cursors.length - 1] ?? null;

    const search = indexed ? query : '';
    const revision = index.status?.revision;
    const ready = index.status !== undefined;
    useEffect(() => {
        if (!ready) return;
        let active = true;
        setError(null);
        if (!indexed) {
            setPage(null);
            setQuery('');
        }
        if (!indexed && !connected) {
            setError('saved_links.offline');
            return;
        }
        // Defer dispatch until the mounting effect has survived strict-mode cleanup.
        const timer = window.setTimeout(async () => {
            if (!active) return;
            try {
                const result = indexed
                    ? await invoke<LinkPage>('cmd_saved_post_index', { ownerId, action: 'search', query: search, beforeId })
                    : await invoke<LinkPage>('cmd_list_saved_links', { ownerId, beforeId });
                if (!active) return;
                const next = result.nextBeforeId;
                if (next !== null && (!Number.isSafeInteger(next) || next <= 0 || (beforeId !== null && next >= beforeId))) {
                    throw new Error('SAVED_LINKS_INVALID_CURSOR');
                }
                const links = result.items.map(destination).filter((item): item is Destination => item !== null);
                setSelected(current => current && links.some(link =>
                    link.messageId === current.messageId && link.url === current.url) ? current : null);
                setPage({ links, next });
            } catch (failure) {
                if (!active) return;
                setPage(null);
                setSelected(null);
                const reason = String(failure);
                setError(reason.startsWith('TELEGRAM_COOLDOWN') ? 'activity.category_rate_limit'
                    : reason.startsWith('SAVED_LINKS_OFFLINE') ? 'saved_links.offline' : 'saved_links.failed');
            }
        }, search ? 180 : 0);
        return () => { active = false; window.clearTimeout(timer); };
    }, [ownerId, beforeId, reload, connected, ready, indexed, search, revision]);

    const copy = async (link: Destination) => {
        const current = capture();
        try {
            await copyToClipboard(link.url);
            if (current()) toast.success(t('operations.link_copied'));
        } catch {
            if (current()) toast.error(t('common.operation_failed'));
        }
    };
    const busy = !page && !error;
    const term = query.trim().toLocaleLowerCase();
    const posts = useMemo(() => {
        if (!page) return;
        const groups = new Map<number, Destination[]>();
        for (const link of page.links) {
            const group = groups.get(link.messageId);
            if (group) group.push(link);
            else groups.set(link.messageId, [link]);
        }
        return Array.from(groups.values(), links => ({
            links,
            body: sanitizeDisplayName(links[0].body ?? '').trim(),
            thumbnail: links[0].thumbnail,
            createdAt: links[0].createdAt,
        }));
    }, [page]);
    const visible = indexed ? posts : posts?.filter(post => !term || post.body.toLocaleLowerCase().includes(term)
        || post.links.some(link => (link.label + ' ' + link.url).toLocaleLowerCase().includes(term)));
    const filter = t(indexed ? 'saved_links.search_index' : 'saved_links.filter');
    const changeIndex = (enable: boolean) => {
        setConfirmClear(false);
        void index.change(enable).then(changed => {
            if (!changed) return;
            setCursors([]);
            setQuery('');
            setPage(null);
            setSelected(null);
        });
    };
    const next = page?.next;
    const paged = !!(cursors.length || next);
    return (
        <>
            {createPortal(<>
                <SearchField containerClassName="min-w-0 flex-1" aria-label={filter}
                    placeholder={filter} value={query} disabled={!indexed && !page?.links.length}
                    onChange={event => {
                        if (indexed) { setCursors([]); setPage(null); }
                        setQuery(event.target.value);
                    }} />
                {!indexed && <IconButton label={t('saved_links.refresh')} disabled={busy || !connected}
                    onClick={() => { setCursors([]); setReload(n => n + 1); }}>
                    <RefreshCw className="h-4 w-4" />
                </IconButton>}
            </>, toolbar)}
            {ready && <div className="flex flex-wrap items-center gap-2 border-b border-app-border-subtle px-4 py-2 text-metadata text-app-text-secondary">
                {index.status ? <>
                    <span className="me-auto">{t('saved_links.indexed')} · {index.status.count}</span>
                    {!connected ? <span>{t('settings.offline')}</span> : index.running ? t('common.syncing')
                        : !index.status.complete && t('activity.status_paused')}
                    <Button size="sm" disabled={!connected && !index.running} onClick={() => { setConfirmClear(false); index.toggle(); }}>
                        {t(index.running ? 'activity.pause' : index.status.complete ? 'common.sync' : 'activity.resume')}
                    </Button>
                    {!index.running && <Button size="sm" disabled={index.pending} onClick={() => setConfirmClear(!confirmClear)}>
                        {t(confirmClear ? 'common.cancel' : 'saved_links.clear_index')}
                    </Button>}
                    {!index.running && confirmClear && <Button size="sm" disabled={index.pending} onClick={() => changeIndex(false)}>
                        {t('saved_links.clear_index')}
                    </Button>}
                </> : <>
                    <span className="me-auto">{t('saved_links.index_notice')}</span>
                    <Button size="sm" disabled={!connected || index.pending} onClick={() => changeIndex(true)}>{t('saved_links.enable_index')}</Button>
                </>}
                {index.failure && <span role="alert">{t(index.failure)}</span>}
            </div>}
            <div className="custom-scrollbar min-h-0 flex-1 overflow-auto px-3 lg:px-5" aria-busy={busy} key={beforeId ?? 'start'}>
                {busy && <div role="status" className="flex items-center justify-center gap-2 py-12 text-ui text-app-text-secondary">
                    <Loader2 className="h-4 w-4 animate-spin" />{t('common.loading')}
                </div>}
                {error && <div className="flex flex-col items-center gap-3 py-12 text-center text-ui text-app-text-secondary">
                    <p role="alert">{t(error)}</p>
                    {(connected || indexed) && <Button onClick={() => setReload(n => n + 1)}>{t('common.retry')}</Button>}
                </div>}
                {visible && !visible.length && <div role="status" className="flex flex-col items-center gap-3 py-12 text-center">
                    <Link2 aria-hidden="true" className="h-8 w-8 text-app-text-tertiary" />
                    <p className="text-ui font-medium text-app-text">{indexed && term ? t('saved_links.search_index') + ' · 0' : t(term || paged ? 'saved_links.no_matches' : 'saved_links.empty')}</p>
                </div>}
                <div className={grid
                    ? 'grid grid-cols-[repeat(auto-fill,minmax(min(100%,19rem),1fr))] items-start gap-4 py-4'
                    : 'mx-auto max-w-3xl space-y-3 py-4'}>
                    {visible?.map(({ links, body, thumbnail, createdAt }) => (
                        <article key={links[0].messageId} className="min-w-0 overflow-hidden rounded-container border border-app-border bg-app-surface-raised">
                            {thumbnail && <LinkImage key={thumbnail} thumbnail={thumbnail} />}
                            <div className="px-4 pt-3">
                                <time className="text-metadata text-app-text-secondary" dateTime={new Date(createdAt * 1000).toISOString()}>{date.format(createdAt * 1000)}</time>
                                {body && <p dir="auto" className="custom-scrollbar mt-2 max-h-72 select-text overflow-auto whitespace-pre-wrap text-ui leading-relaxed text-app-text [overflow-wrap:anywhere]">{body}</p>}
                            </div>
                            <div className="mt-3 divide-y divide-app-border border-t border-app-border bg-app-surface-sunken">
                                {links.map(link => (
                                    <div key={link.url} className="flex min-w-0 items-center gap-2 px-3 py-2">
                                        <div className="min-w-0 flex-1">
                                            <h2 className="truncate text-ui font-semibold text-app-text" title={link.label}><bdi>{link.label}</bdi></h2>
                                            <div className="flex min-w-0 items-center gap-2 text-metadata text-app-text-secondary">
                                                {link.label !== link.host && <bdi dir="ltr" className="truncate">{link.host}</bdi>}
                                                {link.source === 'caption' && <span className="truncate">{t('saved_links.caption')}</span>}
                                            </div>
                                        </div>
                                        <IconButton label={t('saved_links.copy')} onClick={() => void copy(link)}><Copy className="h-4 w-4" /></IconButton>
                                        <Button size="sm" onClick={() => setSelected(link)} trailingIcon={<ExternalLink className="h-3.5 w-3.5" />}>{t('files.open')}</Button>
                                    </div>
                                ))}
                            </div>
                        </article>
                    ))}
                </div>
            </div>
            {paged && <nav aria-label={t('saved_links.tab')} className="flex items-center justify-between gap-2 border-t border-app-border-subtle px-4 py-2">
                <Button size="sm" disabled={busy || !cursors.length} onClick={() => { setPage(null); setCursors(prev => prev.slice(0, -1)); }}
                    leadingIcon={<ChevronLeft className="h-4 w-4 rtl:rotate-180" />}>{t('workspace.previous')}</Button>
                <span className="text-metadata tabular-nums text-app-text-secondary">{cursors.length + 1}</span>
                <Button size="sm" disabled={!next} onClick={() => { if (next) { setPage(null); setCursors(prev => [...prev, next]); } }}
                    trailingIcon={<ChevronRight className="h-4 w-4 rtl:rotate-180" />}>{t('workspace.next')}</Button>
            </nav>}
            {selected && <OpenLink link={selected} onClose={() => setSelected(null)} />}
        </>
    );
}
