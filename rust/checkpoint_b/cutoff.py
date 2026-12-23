"""Did the runner's own stop cut the log? Read the raw log, never change it."""


def parse(text):
    """Frame times, presentation times and the IDs each frame showed."""
    started, presented, discarded, shown = {}, {}, set(), {}
    for line in text.splitlines():
        row = line.split(",")
        try:
            if row[0] == "conversion":
                started.setdefault(int(row[1]), int(row[3]))
            elif row[0] == "submit":
                started[int(row[1])] = int(row[2])
            elif row[0] == "present":
                presented[int(row[1])] = int(row[2])
            elif row[0] == "discard":
                discarded.add(int(row[1]))
            elif row[0] == "visible":
                shown.setdefault(int(row[3]), []).append(row[4])
        except (ValueError, IndexError):
            continue  # the reducer judges malformed records
    return started, presented, discarded, shown


def complete_at(presented, shown, ids):
    """When the last of the IDs first reached the screen, or None."""
    first = {}
    for frame, time in presented.items():
        for key in shown.get(frame, ()):
            first[key] = min(time, first.get(key, time))
    return max(first[key] for key in ids) if first.keys() >= set(ids) else None


def cut_off(data, ids):
    """Why the stop, not the product, left this log incomplete. Else None.

    A frame without feedback counts against the runner only if it was
    submitted after every ID had already been presented on this desktop.
    """
    if data and not data.endswith(b"\n"):
        return "the runner's stop cut the log in the middle of a record"
    started, presented, discarded, shown = parse(data.decode(errors="replace"))
    waiting = started.keys() - presented.keys() - discarded
    if not waiting:
        return None
    done = complete_at(presented, shown, ids)
    if done is None or any(started[frame] <= done for frame in waiting):
        return None
    return (f"the runner stopped the app before {len(waiting)} frame(s), submitted after all "
            f"{len(ids):,} IDs were on screen, got presentation feedback")
