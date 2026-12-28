import { type Dispatch, type SetStateAction, useEffect, useRef } from "react";
import type { ComposerDraft } from "../../lib/drafts";

/** Restores a stored draft into an empty composer, then saves every change. */
export function useDraftStorage(
  draft: ComposerDraft | undefined,
  value: string,
  setValue: Dispatch<SetStateAction<string>>,
) {
  // Saving before the stored text arrived would replace it with an empty draft.
  const loaded = useRef(false);
  const latest = useRef(value);
  latest.current = value;
  useEffect(() => {
    if (draft === undefined) return;
    let active = true;
    loaded.current = false;
    void draft.load().then((text) => {
      if (!active) return;
      loaded.current = true;
      // The person was faster than storage: keep what they typed.
      if (latest.current.length > 0) draft.save(latest.current);
      else if (text.length > 0) setValue(text);
    });
    return () => {
      active = false;
    };
  }, [draft, setValue]);
  useEffect(() => {
    if (loaded.current) draft?.save(value);
  }, [draft, value]);
}
