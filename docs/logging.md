# The log

What ProCraft's log holds, so that a log someone shares with a bug report explains it without
asking them for more. Each kind of line below says where it is written, when, and how it stays
bounded. The same design is meant to be followed by the sibling apps.

## Where it goes

- **Android and iPad:** `procraft.log` in the app's own folder, `procraft-previous.log` beside it
  (`crates/core/src/app_log.rs`). Each line goes in as it comes. A log that reaches 1 MB keeps its
  first 128 KB and its last 512 KB. Help › Share log hands both on as one text file.
- **Desktop:** the same two files in the app's folder (`desktop/src/startup.rs`).
- **Privacy:** on Android and the iPad every line passes through `redact`: home folders,
  shared-storage paths and other apps' file addresses are left out. On every platform, the lines
  below add no layer name, file name, text or artwork content of their own.
- **Format:** `[  12345 ms LEVEL target] message`, the time counted from the run's start.

## Rate limits

Every kind of line is bounded, so a session of many hours stays well under the 1 MB cap:

| Rule | Used by |
|---|---|
| Told only when the value differs from the last told of its kind, and at most once every 2 s for each kind. A burst is told as its latest value, with how many changes it held. | states (`watch_notes::log_state`) |
| First one at once, then at most one line a minute summing up everything since. | odd strokes, the main thread's waits, the drawing's pace, slow plugins, slow saves, undo steps let go for memory |
| At most one line every 30 s for the same warning. Others are counted into the next line. | memory warnings |
| Written once each. The ring keeps the last 100, and a run of the same action within 2 s is one entry with a count. | the actions trail |
| Once for each step it grows past. | GPU memory peaks (256 MB), resident memory (1 GB) |

## Line kinds

### At the start

- **Header:** the app and its version, the device, the system and the ABIs, the memory and the
  app's heap, the screen, the storage free on the app's volume, the chip, wide colour and HDR
  support. Written by the platform.
- **Last runs:** how the last five runs ended (Android's exit reasons, with a native crash's
  signal, frames and last log lines). iPad: the system's crash and hang reports.
- **GPU:** the adapter, its driver, the backend and the device limits. The GPU start record is
  added at Share log.

### States (`target: state`), told at the start and on each change

| Kind | Value | Platforms |
|---|---|---|
| `thermal` | Android: none, light, moderate, severe, critical, emergency or shutdown, with the number. iPad: nominal, fair, serious or critical. | Android 10+, iPad |
| `battery saver` / `low power mode` | on, off | Android, iPad |
| `input device <id>` | name (internal devices only: an external device's name may be its owner's), `vendor:product`, kinds (stylus, touchscreen, mouse, touchpad, keys), sources, pressure, tilt, external. `removed` when it goes. | Android |
| `display` | the mode's pixels, refresh rate, rotation, HDR, wide colour | Android |
| `window` | full screen or multi-window, size in dp | Android |
| `settings changed` | `name=value` for each setting that differs from its default: numbers and switches only, no names or paths | Android (the interface, gestures and transform preferences), desktop |

### The actions trail (`target: trail`)

A fixed ring of the last 100 actions (`crates/core/src/trail.rs`). Noting an action copies about 90
bytes under a lock, with no allocation and no log write. Each entry is written once, as a block:

```
the last 37 actions (512 in this run so far), oldest first, as the log is shared:
    -95.2 s  canvas made, 3000×2000 px, 14 layers
    -80.1 s  tool: erase
    -12.0 s  layer moved (move layer): #2 → #5 from the bottom, of 8
    -11.4 s  touch: undo
    -11.4 s  undo "move layer": 12 to undo, 1 to redo
```

The block is written:
- as the log is shared;
- as the app crashes (a Rust panic, an uncaught Kotlin or Objective-C exception, a Windows
  native crash);
- as the app goes away;
- as an artwork is left;
- as the system warns of memory;
- as the desktop app closes;
- with the next action, once entries have waited 5 minutes.

The entry kinds:
- canvas made (size, layers), canvas let go;
- tool chosen;
- a change to the layers, by its undo step's name (layers before and after, the current one's
  place);
- a layer moved (from and to, counted from the bottom);
- layer rows dragged, and let go without a move (why);
- undo and redo (the step's name, the steps left, whether the history changed), undo turned away
  while a plugin works;
- a selection made (how) or cleared;
- a transform begun (layers it moves, or not begun) and ended (kept or cancelled), with the layers
  shown;
- an adjustment opened (which, or turned away) and closed (kept or cancelled);
- gestures recognised (two-finger undo, three-finger redo, full screen, the quick menu, eyedropper
  picked or cancelled, a shape snapped, a fill, a pen gesture, the colour button tapped, held or
  dragged, and others);
- a plugin's action run (the plugin as a 16-bit number of its id, the action's place, whether it
  ran);
- a stroke ended without a lift (why).

A step's name keeps only its words up to any quote. A name holding `/`, `\`, `:`, `@` or `.` is
written as "a step".

### Input

- **Pointers** (Android): each device's first pointer and hover (tool, source, pressure range,
  buttons, axes), the pen's buttons, how its buttons come as keys, and each device's first pen
  stroke (samples, pressure range).
- **Odd strokes** (`target: strokes`), on every platform, as the shared touches take the input
  (`crates/core/src/odd_strokes.rs`). The line counts:
  - pen strokes of one sample, 3 or more in a row (a driver losing packets);
  - strokes ended without a lift: called off by the system, taken back as a palm, or the lift
    lost (the pointer gone, or the next press came first);
  - a mouse pressed during a pen stroke;
  - a pen's pressure stuck at 0 or at 1 through a stroke of 8 or more samples;
  - fingers landing during pen strokes (told along, not odd by themselves).

  The cost is a few comparisons for each sample. Nothing is logged for a sample.
- **WinTab and Windows Ink** (desktop): the driver, its context, its pressure range, cursors.

### Painting and frames

- **Brush chosen:** name, tool, size on the canvas, dual, wet, how its stamps are laid, and its
  streamline, stabilisation and motion filtering where 5% or more.
- **Canvas made:** time, size, dpi, layers, those kept compressed. Then what the canvas holds on
  the GPU against its layers' budget, and how much its undo history may take.
- **Slow frame** (a frame holding the canvas 200 ms or more): what held it (the GPU wait, what it
  laid), the brush, canvas, zoom, layers visible, new stamps, resident memory.
- **Lock waits:** a thread waiting 1 s or more for the canvas, and where it was taken.
- **The drawing's pace** (`target: pace`, Android and iPad, from the frame loop): once 30 frames are
  counted, at most once a minute, written at the end of a stroke and as the log is shared. It
  gives:
  - the time from the input being taken (or kept while the canvas was busy) to its frame shown:
    median, 95th percentile, worst;
  - how far apart the frames came while input came.

  The cost is one atomic load per input event, and the clock read once a frame.
- **Slow save:** a save of 2 s or more, giving:
  - the layers read ahead and their MB;
  - how long the snapshot held the canvas;
  - the time spent writing;
  - the rest, waiting for a quiet moment.
- **The undo history let go of old steps to stay within its memory:** how many, the MB kept (at
  most once a minute).

### Memory

- **Warnings** (`target: memory`). The sources are:
  - Android: `onTrimMemory` at every level but "interface hidden", and `onLowMemory`;
  - iPad: the system's memory warning;
  - desktop: the commit charge (Windows) or memory available (Linux) within a tenth of its most,
    checked every 10 s.

  Each line gives the warning, the memory available, the resident memory where the system tells
  it, the canvas sessions alive, the last canvas made, and its GPU and undo history MB.
- **Resident memory** grown past each GB while frames are drawn, and in each slow frame's line.
- **GPU memory:** the budget at the canvas's making, each 256 MB peak, and the canvas's holdings
  when its device was lost.

### Freezes

- **The main thread's waits** (`target: freeze`): the app's own thread kept from answering 250 ms
  or more. The first is told at once, then at most one line a minute: how many, the longest, and
  what it was doing. The watch differs by platform:
  - Android: a watch thread asks every 100 ms;
  - iPad: a watch thread asks every 100 ms while the app is in front;
  - desktop: each window event and frame is timed.

  "What it was doing" is the desktop's event kind, or else the last action in the trail.
- **Android only:** a stall of 2 s or more is told with the main thread's stack, and again once it
  answers.

### Plugins (`target: plugins`)

- Each plugin's first start in a run: id, version, KB of code, hooks, milliseconds.
- A plugin that couldn't start, and why. A plugin stopped, and why.
- A plugin slow to start again, or a hook taking 100 ms or more. One hook call in 64 is timed,
  so most calls read no clock (some hooks run for each sample, or many times as the interface is
  laid out). At most one line a minute.

### Saves, storage and exports

- A save that fails says why, and whether the storage was found full. The storage full is told
  once until a save works again.
- Exports and time-lapse exports: each stage, a failure's codec, size and step, Cancel.

### Crashes

- **Android:** an uncaught exception's stack. A native crash's tombstone (signal, cause, threads,
  last log lines) at the next start.
- **iPad:** an uncaught exception's stack. The system's crash and hang reports at the next start.
- **Desktop:** a panic with its backtrace. Windows exceptions and Linux and macOS signals with
  frames, written by the crash handler.

The actions trail goes in with each crash where a handler runs. A native crash on Android leaves
the trail as last written (as the app went away, or on its 5-minute writes).

## Adding a line

- Pick the target and a rate rule from the table above.
- Never log for each sample or each frame. Count instead, and tell the count.
- Leave out anything the person named: layers, files, folders, brushes they named, text.
- Each new kind gets a test of its words, and of its bound.
