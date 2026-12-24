# Changelog

All notable changes to this project are documented in this file. The format
is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

- Local views can now request older timeline pages using the snapshot’s storage cursor. Each read checks access and visibility. Prepending older calls keeps their latest result without disturbing active work.

- A local model that does not fit in the GPU memory is named as such, with what frees memory, instead of a generic engine failure.

- Hosts can word the failures shown to a person, for instance in another language, with `ConversationChannel::with_failure_wording`. Each failure has a stable code.

- The engine adapter offers an optional room-scoped PNG attachment store and image resolver for desktop and terminal hosts.


- Engine hosts can share conversation history, draft reuse and titles. A manual rename takes priority over a pending model suggestion.

- An empty model response shows “No final answer” even when the model's tool call was rejected before execution.

- Hosts can group settings actions, label their state and supply structured sections for diagnostic and configuration panels.

- Hosts can describe model library sources and listings. Desktop frontends can reuse the terminal’s spoken-turn grouping.

- Provider catalogue choices can supply a local brand identifier for a setup action or saved connection, plus a connection type, display endpoint and authentication method.

- Agent catalogue choices can include a display group, purpose, model and connection for native frontends.

- Frontends can use `Session::is_message_streaming` to distinguish a live reply from a completed message in the conversation.

- A partial model turn shows whether it reached a token limit, exhausted its tool rounds, or returned no final answer.

- Native frontends can reuse input recall, reasoning timing and the last reported context after a refusal.

- Embedders can display and navigate the terminal's host-provided input completions and invoke an exact filtered choice.

- Other frontends can use the terminal's send-now behavior through `Session::send_after_interruption`, `send_waiting`, `Session::keep_draft` and `Session::handed_to_a_live_turn`.

### Added

- Hosts can open a live search with `Event::Search`. The terminal sends what is
  typed as `Command::Search` after a 250 ms pause and shows the
  `Event::SearchResults` of the latest query only. A host's refusal of that
  query appears in the selector. Enter invokes the highlighted result like a
  `Choices` entry. While the host answers one query, a later query of the
  same search replaces an earlier one still waiting. Other frontends use
  `Session::set_picker_filter`, `Session::search_request` and `request_search`.

- A failed run shows a context-limit status with an optional host action. For llama.cpp refusals, diagnostics report the requested tokens and server capacity when available.

- Hosts can supply a display name for the active model in the sidebar and footer. Usage reports still use its provider ID.

- Hosts can offer live first-argument choices for composer prefixes. Typing filters the list and Enter or Tab opens the selected choice.

- Hosts can set additional emphasis for individual message bodies with
  `Renderers::set_message_emphasis`. It applies to live and restored messages
  in plain text and Markdown.
- Streamed messages keep their writing order when another message arrives before
  the first word. Returning to an active conversation and reopening its history
  use the row positions supplied by the host.

- `SessionConfig::can_steer_any_turn`, false by default: a message sent while
  the agent's turn runs goes to that turn whoever wrote the message the turn
  answers. Since RoomKit Rust 4c51283 a running turn reads only its own
  author's next messages, so a message for a turn the application opened,
  such as a task's, waited a turn of its own. With the option the view hands
  the message to the running turn itself and stores it as the room's record,
  past the room's inbound hooks and its delivery to other channels.
- Windows, experimental. The interactive session runs in a Windows console. A
  paste, which that console reports as one key per character, stays one paste:
  it keeps its line breaks and sends nothing. Characters typed with AltGr, such
  as `@` on many keyboards, are text rather than shortcuts, and a copy also
  writes the Windows clipboard.
  Alt+V attaches the clipboard's image, since Windows Terminal keeps Ctrl+V.
  A pasted path of a PNG file attaches the image.
  Attached images are kept even where their path passes the 259 characters
  Windows accepts in its usual form, as in most user folders.

### Changed

- Built on RoomKit Rust 8f49956, after 0.3.0, which no longer holds the model
  providers and ends a model's answer in the closed `FinishReason`
  vocabulary, where it ended in a text: an application built on these crates
  pins the same engine revision. The examples take `OpenAi` from
  `roomkit-providers-openai`, at a revision of roomkit-providers built on
  the same engine revision; the provider's name in usage metadata,
  `OpenAIAIProvider`, is unchanged. Like the engine's, that provider
  follows the environment's proxy variables:
  behind a proxy, an example's `--check` reaches its local model through it
  unless `NO_PROXY` names `127.0.0.1`. It refuses a SOCKS proxy named in
  `ALL_PROXY` when it is built, where the engine's failed at its first
  request, and it trusts the certificates `SSL_CERT_FILE` or `SSL_CERT_DIR`
  name, else the system's, where the engine's trusted bundled roots. The
  library crates name no provider, as before, and keep Rust 1.92 as their
  minimum; the examples need Rust 1.94, which that provider asks for, and
  `make msrv` checks the crates without them.

## [0.3.1] - 2026-11-22

### Fixed

- Choice selectors show when a request is pending. Repeated Enter presses submit once, a failed selection can be retried, and a late reply keeps a newer selector open.

- Provider failures use their recorded HTTP status and context limit in both
  streamed and buffered turns. An unreadable response gets its own diagnostic,
  and an unclassified provider failure gives retry guidance when available.
- Enter saves a form of one field. The key moved to the next field, which
  such a form does not have: a pasted value stayed in its field and nothing
  said why, as its line named `Ctrl+S save · Enter next field`. That line now
  reads `Enter save · Esc cancel`; Ctrl+S saves as before, and a form of
  several fields keeps both keys as they were. A form of one field of several
  lines keeps Ctrl+S as its only save, and its line no longer names a next
  field.
- A paste replaces what a secret field held. The field is masked and a
  refused form keeps its draft: a value pasted again after a refusal joined
  the first one unseen, and was refused again.
- A conversation the view left tells the room shown when it waits on the
  person (RMK-1838): a question an agent asks there gives the notice `An agent
  of a conversation you left asks you a question`, and an approval asked
  without a group `… is waiting for your approval`, as an approval of a group
  left already did. The notice ends with `/resume it to answer` when the host
  offers `/resume`, and with `open it again to answer` otherwise. The card
  shows once the view is back in that room.

## [0.3.0] - 2026-11-20

`roomkit-tui` breaks one API: `SessionObservation` has a new field, and the
session observations are `#[non_exhaustive]`. `roomkit-tui-protocol` and
`roomkit-tui-transport` only add. `roomkit-tui-engine` stays on Git, as
roomkit-rs is not on crates.io; it follows roomkit-rs 0.2.0, which is public.

### Added

- A long paste in the composer (three lines or more, or over 500
  characters) goes in as one block, `[Pasted text #1 · 13 lines]`, which the
  cursor moves over and Backspace or Delete remove whole; the message sent
  carries the pasted text in its place, and history recalls the block.

- Web addresses in inline and fenced code carry native terminal links on every
  wrapped row, so Cmd-click or Ctrl-click opens the complete URL; the code's
  text and colors are unchanged.

- Form guidance can opt into the conversation's Markdown renderer, including
  native links with labels. Plain form guidance and field help also share the
  conversation's URL detection.

- HTTP(S) links in conversation text and Markdown labels carry native terminal
  destinations through wrapping and tables; OSC 8 output ends with BEL, and form
  links are visibly underlined.

- Standalone HTTP(S) links in form instructions use native OSC 8 hyperlinks;
  wrapped fragments keep the complete destination for browser opening.

- Web addresses are linked wherever an agent's or a host's text shows: a
  question and its options, an approval's detail, the notices under a card, a
  form or a panel, the welcome screen, a panel's output, a model's reasoning, a
  tool's arguments (compact JSON included) and a sidebar entry's detail, also
  in Unicode quotes or before Unicode punctuation. A notice under a card, a
  form or a panel wraps instead of being cut to a row.

- Host forms can show scrollable instructions beside their fields, notify the
  host on cancellation, and display an asynchronous result while still open.

- The context gauge follows a compaction between turns (RMK-1646): a host
  publishes its estimate as `Event::ContextEstimated`, which the engine gives
  the configured capacity, as it now does any measurement a host publishes,
  and the terminal shows as `~92000/1000000` until the next run measures, live
  and after a relaunch. One told while host work runs shows once it ends.

- Ctrl+A and Ctrl+E move to the start and the end of the line in every text
  field: the composer, a question's own words, a picker's filter and a form.

- An agent can ask the person questions: `ConversationChannel::ask_question`
  shows a RoomKit human-input request's questions to the views of its room
  (`Event::QuestionAsked`, at most four questions of four options, own words
  always allowed), `Command::AnswerQuestion` answers or closes them, and the
  engine resolves or rejects the request with what the agent reads. The
  questions leave the views (`Event::QuestionResolved`) once answered, closed
  or when the asking call ends, and a view coming back to the room sees them
  again. The terminal shows them on a card after any approval: ↑↓ or a digit
  picks, Space toggles on a question taking several, the last row takes the
  person's own words, Enter confirms, Tab and Shift+Tab move between
  questions, Esc closes them unanswered and Ctrl+C interrupts the run. Keys
  count once the card has been on screen for half a second, as on an approval.
  `SessionObservation::questions` lists the questions still open; at most
  16 requests wait at once in a conversation (`MAX_PENDING_QUESTIONS`), and a
  card that leaves the screen is read again before it takes keys.

- A logo can have colored pieces: `Branding::with_logo_tiles` and
  `WelcomeScreen::with_logo_tiles` take rows of `LogoTile`, drawn in the colors
  they name.
- An approval reaches the view wherever it is (RMK-1535).
  `PermissionRequest::with_group` lets any view of a group answer it, and
  `SessionConfig::group` says which group a view is in: the card comes to the
  room shown, with `Permission::origin` naming where it was asked. There Esc
  refuses that one action, and `o` opens its room through `cycle_command`.
- A view moves between rooms while work runs in them (RMK-1535). A command
  allowed while busy can switch the view: it leaves the work running, keeps
  what stops it and its open decisions, and finds them on its return.
  Arriving in a busy room, the view gets the run under way and what its
  current answer has said so far. `CommandHandler::stop_run` stops a run the
  view did not start. `SessionConfig::cycle_command` names a command the
  terminal invokes with `next` or `previous` on Alt+Right and Alt+Left.
- A conversation's total with the work related to it (RMK-1536).
  `Event::RelatedCostUpdated` states what the tasks its agents handed over
  cost; the footer and the sidebar then show the total beside the
  conversation's own cost, partial when something has no price.
- `ToolRenderer::activity`: a call without a public intention reads, on the
  activity line, as its renderer says from its arguments (`Read src/main.rs`),
  and as its tool's name only when the renderer says nothing.
- The turn's prompt cache and the conversation's cost (RMK-1461).
  `TokenUsage::cache_write_input_tokens` counts what a turn wrote to the cache.
  `SessionConfig::pricing` takes the configured model's list price, the kit's
  `ModelPricing`: a snapshot then holds `Snapshot::cost`, every turn of the
  conversation read again, and each turn's report sends `Event::CostUpdated`
  (`ConversationCost`, in millionths of its currency). `conversation_cost` and
  `turn_cost` give a host the same figures. The footer reads
  `turn 15080 in (14785 cached, 300 written) / 85 out · ≈ $0.42`, the sidebar
  `Cache: 14785 read, 300 written` and `Conversation: ≈ $0.42`; a turn with no
  price makes the cost `(partial)`.

- The context follows a long turn (RMK-1333): the engine sends
  `Event::ContextUpdated`, from the kit's `StreamItem::Usage`, after each
  generation, in the capacity the session configured; a stopped run keeps what its
  generations told, a steered message's own turn too, and a turn with no record
  is not told the last one's. A run the kit's close cuts ends `Interrupted`, not
  `Completed`. A person's message no longer clears the restored measure.

- A model's reasoning (RMK-1325): `Event::ThinkingDelta`, which the engine sends
  from the kit's `StreamItem::Thinking`, and `Item::Thinking`, a block the view
  builds. The block shows its last lines and its time while it comes, and folds to
  `∴ Thought for 12.0s` once the model goes on; a click opens it, or F2 once focused,
  which it only is by default with no call in the conversation. Nothing stores it:
  no snapshot holds it, so it does not come back with a conversation.
  Reasoning also tells when a turn read a message it was handed.

- Cut a turn for a message already handed to it (RMK-1311): its line says
  `Ctrl+S to cut it now` while the turn runs. Ctrl+S on an empty composer cuts the
  turn, and `Command::Answer` starts a turn of its own that reads what it was
  handed in the conversation, with nothing new written. A host advertises it with
  `Snapshot::can_answer`, and refines the gate with
  `SessionLifecycle::admit_answer`, which is `admit` by default. The row below
  names Ctrl+S only for what is typed during a run.

### Changed

- A provider's refusal (HTTP 4xx) shows the provider's own words below its
  explanation, within 300 characters and any key masked: OpenCode Go's "hosted
  outside Europe and the United States, select Global" read only as "rejected
  the request format or parameters". A notice too long for the activity row
  follows it on up to five wrapped rows instead of being cut.
- The engine follows roomkit-rs 0.2.0 (4f271c6), which is public: any host can
  build `roomkit-tui-engine` from Git. A model the kit refuses before any
  request, for the API or the tools it serves, reads as
  `provider_model_refused`.
- `SessionObservation`, `RunObservation` and `OperationObservation` are
  `#[non_exhaustive]`: a host reads them, and builds or matches them only with
  `..`. `SessionObservation` gained `questions`, a breaking change for code
  that built it, hence 0.3.0.
- A call the engine refused reads "refused", in its group and its details, in
  place of "declined" and "denied": a rule or its own arguments refuse it as
  often as a person does.

### Fixed

- A steered message's own turn is judged as any turn: it ends `Interrupted`
  only when the person's cut was accepted, and a cut by the kit's close ends
  it `Failed`.
- A slow admission that fails still ends its preparation run.
- A narrow footer drops whole figures instead of cutting one (`/ 45` for 4567
  output tokens).
- A notice the activity row's controls would cut wraps below them.

- Copying with the mouse works on macOS whatever the terminal: outside SSH, a
  copy also writes the Mac's own clipboard, beside OSC 52, which Terminal
  ignores and iTerm2 refuses by default. The notice then reads `Copied`.

- A web address in a notice, such as the settings page a provider's refusal
  names, carries a native link on every row it wraps onto, so Cmd-click or
  Ctrl-click opens the complete URL. Copying a notice with the mouse no longer
  replaces it with the copy confirmation.

- Resuming or opening a conversation restores input recall from its saved local
  messages. Recall no longer mixes conversations or turns a saved message into
  a command when it begins with an action prefix.

- Up/Down browse whole input-history entries, including multiline messages and
  commands, without getting trapped by line movement or completion menus.
  Returning to the unfinished draft restores its text and cursor position.

- ChatGPT plan usage limits are reported as quota failures, including when
  a Responses stream labels them as invalid requests. The message points to
  ChatGPT Settings > Usage for the plan or app limit.

- A streamed turn that stops after tools now reports its loop's failure and
  reason, including the tool round limit, instead of appearing completed
  without an answer. The terminal explains the stop once and retains completed
  tool results; a later message can continue the conversation.

- A question card took digits but not the arrows, Enter or Tab: the terminal
  took a frame with no input cursor and no approval for an undersized screen and
  dropped those keys. A card shown whole now takes them.

- Provider errors, including native Anthropic status envelopes, explain access,
  credit, quota, overload, context and parameter failures without exposing raw
  payloads. Diagnostics retain the HTTP status when present. A streamed turn
  with a completed generation but no text or tool reports a missing answer,
  preserving the engine's retries and usage updates.

- A provider failure in a streamed run is explained once, a steered message's
  own turn included. The run's stream told it, then the turn that delivered the
  message told it again: a client printing notices showed "Cannot reach the
  model server" twice.

- A request refused past the model's context window says so. The kit's own
  failure when its compaction cannot make room, `Context too large but …`, read
  as `Engine execution failed`: it now reads as `context_limit`, as does every
  wording `roomkit_ai::is_context_overflow_message` reads as a refusal, such as
  `prompt is too long`. The notice no longer sends the person to a new session
  only: `Disconnect tools, compact the conversation or start a new one, or use a
  model with more capacity.` The engine also sends `Event::ContextExceeded` with
  the refused run, and the view shows `Refused: over capacity` above the last
  measurement in the sidebar, `context refused (last report)` in the footer,
  until the next run or a model change. Before, the gauge kept an earlier
  measurement, such as 9.6% used, beside the refusal.
- A prompt's cache writes count in the turn's input and in the context
  (RMK-1457). Since roomkit-rs f86cbb1 a Chat Completions usage reports them
  apart from `input_tokens`, as `cache_creation_input_tokens`: a prompt of 10,000
  tokens that wrote 3,000 to the cache read 7,000 in the footer and the sidebar.
- A turn stopped with no message of its own keeps its measure (RMK-1344): its record
  rides its last row since roomkit-rs b96ca1e, and both the stop and a later
  restore read it there; a turn that told no usage leaves no measure, not the last
  turn's.
- A click on a reasoning block opens that block alone in the activity view, where
  it opened every call below it too (RMK-1332).
- A message handed to the running turn stays below what the turn writes without
  it, up to the turn's next stop (RMK-1317). What follows goes below it, and its
  line turns to `read by the turn`: `Steering::Read`.
- A message written while the answer streams stays below what it had written; a
  finished answer keeps its draft's place, and an answer after blanks stays below
  the tools of its turn.

## [0.2.0] - 2026-11-03

The first release on crates.io: `roomkit-tui-protocol`, `roomkit-tui-transport`
and `roomkit-tui`. `roomkit-tui-engine` stays on Git, as it depends on roomkit-rs
by Git; a host using it takes `roomkit-tui` from the same commit.

### Added

- Send a message now (RMK-1285, RMK-1303): Ctrl+S, or Ctrl+Enter where the
  terminal reports it, interrupts whatever runs, a message's own turn included,
  and sends the draft once nothing runs any more, in a turn of its own. A
  message whose turn is cut stays in the conversation, and that next turn reads
  it. The draft stays in the composer until the host takes it, and only unedited;
  Esc keeps it, and a host that refuses it as busy is asked again for up to 30
  seconds without a run. The terminal asks for the kitty keyboard protocol's
  `DISAMBIGUATE_ESCAPE_CODES` and removes it once on exit or on a panic. In
  terminals with the protocol, Shift+Enter inserts a line break, and Ctrl+[,
  Ctrl+M and Ctrl+I no longer stand for Esc, Enter and Tab.
- Write to the model while it works (RMK-1161). For an agent registered with
  `AiChannelOptions::steer_room_turns`, a streaming console advertises
  `Snapshot::can_steer`: the engine reads it from the agent's registered
  channel, and the host declares nothing (RMK-1256). A message
  submitted while that agent's turn streams, and is not being interrupted,
  goes to the turn, which reads it at its next step, instead of being refused
  as busy. It passes the host's admission like any message.
  `Event::MessageSteered` names the turn, and `Event::RunStarted::answers`
  names the message a run answers: a message the turn no longer read gets a
  turn of its own, which the view shows, can interrupt, and whose decisions
  are stored. The host hears that turn start through
  `SessionLifecycle::started`, before its loop asks the model (RMK-1232).
  Host preparation, command work, another agent's stream, images and
  buffered consoles stay busy. `roomkit-chat` enables it, and
  `scripts/check-steering.py` drives it on a real pseudo-terminal.

### Changed

- `Event::RunStarted` has an `answers` field; constructing it now names one
  (`None` when the run answers no message).
- The engine follows roomkit-rs 9830bc4, whose channel, hook and AI APIs
  follow Python's, and whose OpenAI provider sends an output cap only when
  configured. A round of tool calls that opens by repeating the text of the
  round before reaches the room, and the view, from where it goes on, as in
  Python. A stopped answer is stored once its turns are over: a buffered
  console may receive it after its run ended. Tool approvals are asked from a
  `BEFORE_TOOL_USE` hook registered with `kit.hook`, and `roomkit-openai`
  reports its provider as `OpenAIAIProvider`, the name a view's `ModelInfo`
  must carry for its context and token usage to show.
- `ConversationChannel::ask_tool_permission` refuses a call made outside a
  room: no view can answer it.
- `ConversationChannel` declares a window of 50 recent events, so a turn's
  requester is still found beside an agent declaring no window
  (`max_context_events: 0`), which then reads those 50 events, as every
  agent did before roomkit-rs 93e757c.
- `roomkit-chat` sends RoomKit's default temperature, 0.7, as Python does.

## [0.1.0] - 2026-11-01

Initial public release.

### Added

- `Event::TitleChanged` renames the displayed conversation in place, even
  while it executes: the header and `SessionObservation::title` follow, and
  the history, draft, scroll position and selection are kept. The engine
  keeps each mode or title change a host publishes, from a command result or
  its subscription, so later snapshots show it; a change the terminal would
  ignore is not kept.
- `ExecutionContext::ask_permission` lets host work ask the person who
  invoked the command. The request stays in that run whatever else runs in
  the room, is denied once the work is interrupted, and its decision is stored
  when the work settles.
- A `CommandExecution` is rejected, and nothing starts, when its run identity
  is longer than 226 bytes or repeats the last run of a room a view watches: a
  terminal could not follow it.
- `Snapshot::validate` (with `SnapshotError`, which names the refused
  command, composer action or permission by position), `ModeState::fits`,
  `Permission::fits` and their limits in `limits` let hosts check what they
  send against the rules terminals apply. The engine validates every snapshot
  it sends: a `CommandResult::Switch` to a view a terminal would refuse is
  rejected as invalid and the current view kept, and attaching such a view
  fails with `AdapterError::InvalidSnapshot` before anything is sent.
- `roomkit-tui-protocol`: runtime-independent, serializable requests, events
  and structured results, with scoped identities, stable operation IDs for
  retries, an optional operation lifecycle, host forms, panels and sidebars.
- `roomkit-tui-transport`: bounded, ordered in-process request and event
  queues shared by terminals and hosts.
- `roomkit-tui`: an embeddable Crossterm terminal with:
  - streaming CommonMark/GFM messages with syntax-highlighted code;
  - tool cards with structured results, custom renderers and an optional
    compact activity view;
  - one-time approval cards and host-confirmed decision receipts;
  - host commands with argument menus, choice pickers, interaction modes,
    forms with masked secrets, live panels and background-work status;
  - elapsed run time, interruption, and context and token usage display;
  - several live runs per room, such as host work and an agent turn for
    another channel's message, each with its approval requests on screen;
  - branding, themes, `NO_COLOR` support, a configurable composer, an optional
    sidebar and welcome screen;
  - sidebar meters: a stacked bar and legend for any proportion, and a context
    breakdown whose remainder follows each measurement, with categorical theme
    colors, or distinct glyphs without color;
  - mouse tool expansion, OSC 52 copy, clipboard image attachments and
    optional OSC 7501 program status. A selection in the conversation
    scrolls it, by the wheel or past its edge while the button is held, and
    copies lines no longer on screen; once copied it stays highlighted;
  - passive session observation and deterministic headless rendering;
  - a host `ExitWarning` stating what exiting stops: the exit hint shows it,
    and Ctrl+D then asks for a second press within two seconds.
- `roomkit-tui-engine`: an adapter for application-owned RoomKit engines,
  with streaming, history restoration, approvals bridged from tool hooks,
  scoped cancellation, application commands and long-running host work, safe
  engine diagnostics, usage measurements and host lifecycle callbacks. Started
  tool calls show as running, and as pending while a decision of their turn
  is unanswered.
- Examples: two scripted hosts that need no credentials or network, and
  `roomkit-chat`, which runs the RoomKit engine with an OpenAI-compatible
  endpoint and SQLite persistence. Each has a headless `--check` mode.

### Security

- A new approval card ignores answers until it has been on screen for half a
  second, and Shift+Tab never changes the host's mode while a decision is on
  screen. A card that cannot be shown in full asks for a larger terminal.
- Approvals are shown only in full; bidirectional text controls are removed.
- Only the person who started a run can answer its approvals, and a decision
  is recorded only once the waiting action received it.
- A view reserves its room atomically, so concurrent views never start two
  operations in one room.
- Host snapshots, approvals and command arguments are bounded.
- A panic on the terminal thread restores the terminal before it is reported.
- `roomkit-chat` refuses to send an API key over plain HTTP to another host.

[Unreleased]: https://github.com/roomkit-live/roomkit-tui/compare/v0.3.1...HEAD
[0.3.1]: https://github.com/roomkit-live/roomkit-tui/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/roomkit-live/roomkit-tui/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/roomkit-live/roomkit-tui/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/roomkit-live/roomkit-tui/releases/tag/v0.1.0
