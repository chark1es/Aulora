// The clock of whatever the page draws. Safari runs the timers of a page once a second while
// its window is covered or nobody does anything in it, and those of a thread go on. The next
// beat waits until the page has drawn, as its own timers would.
const beats = new Map();

onmessage = ({ data: { beat, every, drawn } }) => {
  const known = beats.get(beat);
  if (every) {
    const made = { waits: false };
    made.timer = setInterval(() => {
      if (made.waits) return;
      made.waits = true;
      postMessage(beat);
    }, every);
    beats.set(beat, made);
  } else if (drawn) {
    if (known) known.waits = false;
  } else {
    clearInterval(known?.timer);
    beats.delete(beat);
  }
};
