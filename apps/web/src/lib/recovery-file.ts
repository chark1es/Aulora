import type { RecoveryArchive } from "@aulora/core/recovery";
import { invokeDesktopCommand, invokeDesktopRaw, isDesktop } from "./desktop";

/**
 * Saves an archive where the person chooses: a save dialog on desktop, the
 * browser's Downloads otherwise. Resolves `false` when the dialog was cancelled.
 * A browser never reports whether the download finished, so the caller must ask
 * before it deletes anything.
 */
export async function saveRecoveryArchive(archive: RecoveryArchive): Promise<boolean> {
  if (isDesktop()) {
    // The shell keeps the chosen path to itself; the page never names a path.
    const chosen = await invokeDesktopCommand("choose_recovery_destination", {
      fileName: archive.name,
    });
    if (chosen !== true) return false;
    await invokeDesktopRaw("write_recovery_archive", archive.bytes);
    return true;
  }
  const url = URL.createObjectURL(
    new Blob([archive.bytes as unknown as BlobPart], { type: "application/zip" }),
  );
  const link = document.createElement("a");
  link.href = url;
  link.download = archive.name;
  link.click();
  // Revoking at once can cancel the download in some browsers.
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, 60_000);
  return true;
}
