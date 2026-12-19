// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
pub struct Subcommand {
    pub name: &'static str,
    pub usage: &'static str,
    pub summary: &'static str,
    pub details: &'static str,
}

pub const SUBCOMMANDS: &[Subcommand] = &[
    Subcommand {
        name: "info",
        usage: "info FILE",
        summary: "print a presentation's slides, layouts and theme as JSON",
        details: "Prints FILE (.ldeck or .pptx) as JSON: its slides (index, id, title, layout, how many shapes,
notes, transition), its layouts, theme fonts, sections and slide size.

The shapes of one slide, with their ids, boxes and text, come from the slide.inspect command:

  lantern-deck-cli run --in deck.ldeck --print --cmd 'slide.inspect={\"index\":0}'",
    },
    Subcommand {
        name: "render",
        usage: "render (FILE | --sample) [--slide N | --all] [--scale S] [--edit] [--transparent] OUT",
        summary: "draw slides as PNG images",
        details: "Draws slides of FILE, or of the sample presentation with --sample, as PNG images. FILE comes first;
OUT is the image to write. With --all, OUT is a folder that gets one slide-01.png, slide-02.png… per
slide. Prints each image's path and size.

  --slide N        the slide at index N; indices start at 0, and 0 is the default
  --scale S        pixels per point, 2 by default: a 960×540 slide becomes 1920×1080
  --edit           draw what the editor shows: placeholder prompts and their dashed outlines
  --transparent    leave the slide background out, so only what is on the slide is drawn

  lantern-deck-cli render deck.ldeck --slide 2 slide-3.png",
    },
    Subcommand {
        name: "render-transition",
        usage: "render-transition FILE --slide N --t T[,T...] [--width PX] OUT.png",
        summary: "draw frames of the transition into a slide as PNG images",
        details: "Draws the transition into slide N of FILE at each time T, from 0 (the slide before) to 1 (slide N),
as PNG images. With one T, OUT.png is the image; with several, each frame is written next to it as
OUT-t0.250.png and so on. Prints each image's path, size, transition and time.

  --slide N    the slide the transition leads into; indices start at 0
  --t T,T...   the times to draw, comma-separated
  --width PX   the image width in pixels, twice the slide width in points by default

  lantern-deck-cli render-transition deck.ldeck --slide 1 --t 0.25,0.5,0.75 fade.png",
    },
    Subcommand {
        name: "convert",
        usage: "convert IN OUT [--pdf-cancel-file FILE]",
        summary: "save a presentation in the format OUT's extension names",
        details: "Opens IN (.ldeck, .deckcraft, .slidecraft, .pptx or .odp) and writes it to OUT in the format its
extension names. Text and Markdown contain the outline. PNG and JPEG contain the first slide.
Animated GIF contains one frame per slide. Prints OUT. ODP saves list possible losses on stderr.
To export video, use `run --export`.

PDF export reports slide progress on stderr. To cancel, create the file named by
--pdf-cancel-file before or during rendering. A cancelled PDF export leaves OUT untouched.

  lantern-deck-cli convert deck.ldeck deck.pptx",
    },
    Subcommand {
        name: "run",
        usage: "run [--in FILE | --sample] [--cmd COMMAND[=PARAMS] | --cmd-file FILE]... [--save OUT] [--export OUT [--export-params JSON]] [--pdf-cancel-file FILE] [--print]",
        summary: "run commands on a presentation, then save or export it",
        details: "Runs commands, in order, on one presentation: FILE with --in, the sample presentation with --sample,
else a new one with an empty title slide. Then --save writes the presentation as convert writes it.
--export writes images of the current slide by default and also supports .mp4 and .mov video.
--export-params passes file.export options as one JSON object, such as
'{\"width\": \"large\", \"secondsPerSlide\": 3, \"loop\": false, \"slides\": [0, 1, 2]}' for a GIF
(`lantern-deck-cli describe file.export` lists them).

PDF exports report slide progress on stderr. Creating the file named by --pdf-cancel-file
cancels PDF exports before or during rendering and leaves their destinations untouched.

Each --cmd is one command: COMMAND is a command id, then `=`, then the command's parameters as one
JSON object. Quote it for the shell. A command that needs no parameters is just its id.

--cmd-file FILE reads the same commands from a UTF-8 text file, one per line, avoiding shell quoting
and command-line length limits. Each line can be up to 16 MiB, including commands with embedded
media data. Blank lines and full-line # comments are ignored, as is surrounding whitespace. CRLF
line endings and an optional UTF-8 BOM at the start of the file are accepted.
Repeat --cmd-file or mix it with --cmd: commands execute in the order those options appear.
File errors name the path; line-reading, JSON and command errors also name the line number.

  lantern-deck-cli run --cmd-file commands.txt --cmd slide.next --save result.ldeck

  lantern-deck-cli run \\
    --cmd 'slide.new={\"layout\":\"titleOnly\",\"title\":\"Q3 results\"}' \\
    --cmd 'shape.insert={\"preset\":\"roundRect\",\"rect\":[80,160,320,120],\"text\":\"Revenue\"}' \\
    --cmd 'format.size={\"size\":28}' \\
    --save q3.ldeck

`lantern-deck-cli commands` lists the command ids; `lantern-deck-cli describe COMMAND` explains one and its
parameters.

What the ids don't say:
- Positions and sizes are in points on a 960×540 slide, x to the right and y down; a rect is
  [x, y, width, height].
- Slide indices start at 0. slide.new inserts after the current slide and makes the new one current;
  slide.go {\"index\": N} makes slide N current.
- Shape ids are looked up on the current slide only.
- A command that adds a shape (shape.insert, insert.textBox, insert.table…) selects it. format.* acts
  on the selected text or shapes; edit.select {\"ids\": [...]} selects others. Many shape commands
  take the ids directly; `lantern-deck-cli describe COMMAND` says what a command acts on.

If a command fails, run stops there and saves nothing. --print shows each command's answer, such as
the id of an inserted shape.",
    },
    Subcommand {
        name: "commands",
        usage: "commands [FILTER]",
        summary: "list the commands run can use, one per line",
        details: "Lists the commands that run --cmd, app and the MCP server take, one per line: the id, its name in
the app and its parameters. FILTER keeps the commands whose id or name contains it, ignoring case.

  lantern-deck-cli commands format.

In the parameters, `?` marks an optional one, a spaced ` | ` separates alternatives and `→` shows what
the command answers. `lantern-deck-cli describe COMMAND` spells one command out.",
    },
    Subcommand {
        name: "describe",
        usage: "describe COMMAND",
        summary: "explain one command and its parameters",
        details: "Explains one command: what it is in the app, each of its parameters, what it answers, and how run
calls it.

  lantern-deck-cli describe shape.insert",
    },
    Subcommand {
        name: "app",
        usage: "app [--port PORT] COMMAND [PARAMS] | --method METHOD [PARAMS]",
        summary: "run a command in the Lantern Deck app started with --control",
        details: "Sends one request to the Lantern Deck app started with `lantern-deck --control PORT` (port 7979 by default)
and prints its answer as JSON. COMMAND [PARAMS] runs a command, as run --cmd does; --method METHOD
[PARAMS] calls a control-channel method such as ui.screenshot. PARAMS is a JSON object.
Set LANTERN_DECK_CONTROL_TOKEN in the client's environment to the app session token.

  lantern-deck-cli app shape.insert '{\"preset\":\"star5\",\"rect\":[100,100,200,200]}'
  lantern-deck-cli app --method ui.screenshot '{\"path\":\"/tmp/shot.png\"}'",
    },
    Subcommand {
        name: "mcp",
        usage: "mcp [--sample] [--automation-read-root DIR]... [--automation-write-root DIR]...\n       lantern-deck-cli mcp --unconfined [--connect PORT] [--sample]",
        summary: "serve the commands to an agent over MCP on stdio",
        details: "Runs a Model Context Protocol server on stdin and stdout. It works on its own presentation without a
window, or with --connect PORT (or loopback host:port) on the Lantern Deck app started with --control PORT.
Connected mode requires LANTERN_DECK_CONTROL_TOKEN in the client's environment.
--sample opens the sample presentation.

The in-process server confines reads and writes to the working directory by default.
--automation-read-root DIR and --automation-write-root DIR limit access to the specified folders,
following links. Repeat either flag to grant access to more folders. When you specify any roots,
an omitted root grants none of its access. --unconfined (alias --unrestricted) disables confinement
and conflicts with root flags. --connect requires --unconfined because the desktop app handles file access.",
    },
    Subcommand {
        name: "bench",
        usage: "bench (FILE | --sample) [--runs N] [--json]",
        summary: "time opening, drawing, saving and exporting a presentation",
        details: "Times how long FILE, or the sample presentation with --sample, takes to open, to draw each slide, to
save as .ldeck and .pptx, to reopen as .pptx and to export as .pdf, and the peak memory. Prints the
median and slowest of N runs (5 by default, 1 to 1000) as a table, or as JSON with --json.

  lantern-deck-cli bench deck.pptx --runs 10",
    },
    Subcommand {
        name: "links",
        usage: "links",
        summary: "print the Lantern Deck community and project links",
        details: "Prints the Lantern Deck community and project links.",
    },
    Subcommand { name: "version", usage: "--version", summary: "print the version", details: "Prints the version of lantern-deck-cli." },
];

pub fn page(name: &str) -> Option<String> {
    let name = match name {
        "help" | "--help" | "-h" => return Some(overview()),
        "--version" | "-V" => "version",
        name => name,
    };
    let sub = SUBCOMMANDS.iter().find(|s| s.name == name)?;
    let formats = match sub.name {
        "convert" | "run" => {
            use lantern_deck_engine::cmd::file::WRITABLE_EXTENSIONS;
            format!("\n\nOutput extensions: .{}", WRITABLE_EXTENSIONS.join(", ."))
        }
        _ => String::new(),
    };
    Some(format!("usage: lantern-deck-cli {}{formats}\n\n{}", sub.usage, sub.details))
}

pub fn overview() -> String {
    let width = SUBCOMMANDS.iter().map(|s| s.usage.split(' ').next().unwrap_or_default().len()).max().unwrap_or_default();
    let list: Vec<String> =
        SUBCOMMANDS.iter().map(|s| format!("  {:<width$}  {}", s.usage.split(' ').next().unwrap_or_default(), s.summary)).collect();
    format!(
        "lantern-deck-cli works on Lantern Deck presentations (.ldeck, .pptx) without a window.

{}

A presentation is edited by running commands on it:

  lantern-deck-cli run --cmd 'slide.new={{\"title\":\"Q3 results\"}}' --save q3.ldeck

`lantern-deck-cli help SUBCOMMAND`, or `lantern-deck-cli SUBCOMMAND --help`, explains one subcommand;
`lantern-deck-cli help run` explains how to write a command.

If an output reader closes early, run, render, render-transition and convert continue; their exit
status reflects the work, not output delivery. Stop the process to cancel them.",
        list.join("\n")
    )
}
