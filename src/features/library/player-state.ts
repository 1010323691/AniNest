import { create } from "zustand";
import type { MediaFile } from "@/types/library";
import type { OnlineSession } from "@/features/online/online-store";
import { clientId, useSourcePicker } from "@/features/online/online-store";
import { flushStreamQuality } from "@/features/online/stream-quality";
import { ipc } from "@/services/ipc";

type PlayerSource = { kind: "library"; file: MediaFile } | { kind: "online"; session: OnlineSession };
interface PlayerState {
  source: PlayerSource | null;
  generation: number;
  open: (source: PlayerSource | null) => void;
}
let selection = 0;
/** Invalidate delayed target and file lookups as soon as a new selection begins. */
export function beginSelection() {
  const request = ++selection;
  return () => request === selection;
}

export const useWebPlayer = create<PlayerState>((set, get) => ({
  source: null,
  generation: 0,
  open: (source) => {
    beginSelection();
    const previous = get().source;
    if (previous?.kind === "online") flushStreamQuality(previous.session.lease.playbackId);
    set({ source, generation: get().generation + 1 });
    useSourcePicker.setState({ target: null });
    if (previous?.kind === "online") void ipc.releaseStream(previous.session.lease.playbackId, clientId).catch(() => {});
  },
}));

/** The native player now owns the lease and releases it on exit. */
export function finishHandoff(session: OnlineSession) {
  const { source, generation } = useWebPlayer.getState();
  if (source?.kind === "online" && source.session === session) useWebPlayer.setState({ source: null, generation: generation + 1 });
}
