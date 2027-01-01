import { createContext } from 'react';

export const SavedFilePosts = createContext<{
    open: (id: number) => void;
    summaries: ReadonlyMap<number, string>;
} | null>(null);
