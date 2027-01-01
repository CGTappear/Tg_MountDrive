import { invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';

interface IndexStatus {
    feed?: boolean;
    revision: string;
    complete: boolean;
    count: number;
}

export function useSavedPostIndex(ownerId: string, connected: boolean, feed: boolean, single: boolean) {
    const [status, setStatus] = useState<IndexStatus | null>();
    const [running, setRunning] = useState(false);
    const [pending, setPending] = useState(false);
    const [failure, setFailure] = useState<'activity.category_rate_limit' | 'saved_links.failed' | null>(null);
    const recent = useRef(false);
    const request = (action: string) => invoke<IndexStatus | null>('cmd_saved_post_index', { ownerId, action });

    useEffect(() => {
        let active = true;
        void invoke<IndexStatus | null>('cmd_saved_post_index', { ownerId, action: 'status' }).then(value => {
            if (!active) return;
            if (single || (feed && !value?.feed)) { setStatus(null); return; }
            setStatus(value ?? null);
            if (value?.complete) {
                recent.current = true;
                setRunning(true);
            }
        }).catch(() => {
            if (active) { setStatus(null); setFailure('saved_links.failed'); }
        });
        return () => { active = false; };
    }, [ownerId, feed, single]);

    // Wait between pages. A pause lets the current transaction finish, but
    // prevents the next request. The native cursor survives closing this view.
    useEffect(() => {
        if (!running || !connected || !status || pending) return;
        const timer = window.setTimeout(async () => {
            setPending(true);
            try {
                const result = await request(recent.current ? 'recent' : 'step');
                if (result?.complete) recent.current = false;
                setStatus(result);
                if (!result || result.complete) setRunning(false);
            } catch (error) {
                setRunning(false);
                setFailure(String(error).startsWith('TELEGRAM_COOLDOWN')
                    ? 'activity.category_rate_limit' : 'saved_links.failed');
            } finally {
                setPending(false);
            }
        }, status.complete || !status.count ? 500 : 1500);
        return () => window.clearTimeout(timer);
    }, [running, connected, ownerId, status, pending]);

    const change = async (enable: boolean) => {
        setPending(true);
        setRunning(false);
        setFailure(null);
        recent.current = false;
        try {
            const result = await request(enable ? (feed ? 'enableFeed' : 'enable') : 'clear');
            setStatus(result);
            setRunning(!!result);
            return true;
        } catch {
            setFailure('saved_links.failed');
            return false;
        } finally {
            setPending(false);
        }
    };
    return {
        status, running, pending, failure, change,
        toggle: () => { recent.current = false; setFailure(null); setRunning(!running); },
    };
}
