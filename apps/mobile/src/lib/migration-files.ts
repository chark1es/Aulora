import {
  type ProfileHandoffStore,
  type ProfileStore,
  readChoicesHandoff,
  recordDebugFailure,
  withProfileHandoff,
} from "@aulora/core";
import {
  type RecoveryArchive,
  type RecoveryAttachment,
  recoverySnapshot,
} from "@aulora/core/recovery";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Directory, File, Paths } from "expo-file-system";
import { AppState } from "react-native";
import { collectRecovery } from "./recovery";

/**
 * Files a 2.0 build reads after it replaces this app in place, under
 * `migration/v1` in the app's documents directory, and the recovery export.
 * `docs/rust-redesign/client-handoff.md` is the contract.
 */

let writes: Promise<unknown> = Promise.resolve();

/**
 * Writes `<name>.new` in full, then moves it over `<name>`. Android renames in
 * one step. iOS removes the old file first, so a reader that finds no `<name>`
 * must read `<name>.new`, which is complete at that point.
 */
function replaceFile(name: string, text: string): Promise<void> {
  const write = writes.then(async () => {
    const directory = new Directory(Paths.document, "migration", "v1");
    directory.create({ idempotent: true, intermediates: true });
    const next = new File(directory, `${name}.new`);
    await next.write(text);
    await next.move(new File(directory, name), { overwrite: true });
  });
  writes = write.catch(() => undefined);
  return write;
}

export function profileHandoffStore(store: ProfileStore): ProfileHandoffStore {
  return withProfileHandoff(
    store,
    (handoff) => replaceFile("profiles.json", JSON.stringify(handoff)),
    (error) => {
      recordDebugFailure("handoff.profiles", error);
    },
  );
}

/** Copies unsent work into the documents directory; never throws. */
export async function writeRecoverySnapshot(): Promise<void> {
  try {
    const accounts = await collectRecovery(AsyncStorage);
    await replaceFile(
      "recovery.json",
      recoverySnapshot(accounts.map(({ server, userId, items }) => ({ server, userId, items }))),
    );
  } catch (error) {
    recordDebugFailure("handoff.recovery", error);
  }
}

/** Copies the choices for this phone into the documents directory; never throws. */
export async function writeChoicesHandoff(): Promise<void> {
  try {
    const handoff = await readChoicesHandoff((key) => AsyncStorage.getItem(key));
    await replaceFile("choices.json", JSON.stringify(handoff));
  } catch (error) {
    recordDebugFailure("handoff.choices", error);
  }
}

/** Refreshes both copies at startup and whenever the app leaves the foreground. */
export function watchHandoffFiles(): () => void {
  const refresh = () => {
    void writeRecoverySnapshot();
    void writeChoicesHandoff();
  };
  refresh();
  const subscription = AppState.addEventListener("change", (state) => {
    if (state !== "active") refresh();
  });
  return () => {
    subscription.remove();
  };
}

/** Bytes of an attachment this device cached when it was shared or opened. */
export async function readLocalAttachment(
  attachment: RecoveryAttachment,
): Promise<Uint8Array | null> {
  const directory = new Directory(
    Paths.cache,
    "shared-attachments",
    attachment.fileId.replace(/[^a-zA-Z0-9_-]/g, "_"),
  );
  if (!directory.exists) return null;
  const file = directory.list().find((entry): entry is File => entry instanceof File);
  return file === undefined ? null : await file.bytes();
}

function unusedName(directory: Directory, name: string): string {
  const taken = new Set(directory.list().map((entry) => entry.name));
  const base = name.replace(/\.zip$/, "");
  let candidate = name;
  for (let copy = 2; taken.has(candidate); copy++) candidate = `${base}-${copy}.zip`;
  return candidate;
}

/**
 * Asks for a folder with the system picker (Files on iOS, the document picker
 * on Android) and writes the archive there. Resolves `false` when cancelled.
 */
export async function saveRecoveryArchive(archive: RecoveryArchive): Promise<boolean> {
  let directory: Directory;
  try {
    directory = await Directory.pickDirectoryAsync();
  } catch (error) {
    if (/cancel/i.test(String(error))) return false;
    throw error;
  }
  const file = directory.createFile(unusedName(directory, archive.name), "application/zip");
  await file.write(archive.bytes);
  return true;
}
