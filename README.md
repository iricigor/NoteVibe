# NoteVibe

Ultra-fast, minimal AI notepad for Windows, built in Rust with GitHub Copilot.

- **Starts instantly.** It opens on an empty page. The active note's title is a dropdown,
  grouping **Open notes** separately from unopened notes in the **Previous session**.
  Browsing the list does not read their text. The last-used note is read in the background
  after the first frame; other previous notes load only when selected.
- **Plain text first, Markdown when you write it.** NoteVibe switches a tab to Markdown after you
  type markers (`# `, `- `, `1. `, `> `, ` ``` `, `**bold**`, `[x]`) on two different lines.
  Styling is applied in place: headings get larger, `#`, `-` and `**` stay visible but dimmed, and
  the text itself never changes. Click the red **Markdown** pill to go back to plain text.
  `.md` files open in Markdown mode.
  Click the disclosure arrow beside a heading to collapse or expand its section.
  Collapsed headings keep a small gap below them so adjacent sections stay easy to read.
  A collapsed H2 hides its following text and all H3-H6 subsections, stopping at the
  next H1 or H2. Folding never changes the note's text; typing, pasting, or undoing
  reveals folded sections before editing. Fold state is kept per open note, not saved.
- **Copilot on any selection.** Select text to get **Rewrite · Formal · Shorter · Translate ·
  Ask…**. The answer streams into a review card: **Accept** (Ctrl+Enter), **Copy** or **Reject**
  (Esc). An accepted change is undone in one step with Ctrl+Z.
- **Two workflows, four styles.** Open **File menu → Settings** to choose **Writing Sheet**
  (a centered, unboxed writing column) or **Revision Bench** (a wider editor and an
  on-demand, resizable AI review pane beside the original text). Choose **Swiss**
  (precise lines and red accents), **Paper** (ivory, serif document text and amber),
  **Nordic** (soft surfaces and sage), or **Mono** (fixed-width document text, cool
  surfaces and blue). Revision Bench + Paper is the default.
  Workflow and style are remembered independently of light/dark appearance.
  Changing them does not load Copilot or change your notes.
  Settings opens as a full in-app page with visual style previews and grouped sections.
  Changes are remembered immediately. Choose **Back to note** or press Escape to return
  to your note; clicking the page background does not dismiss Settings.
- **One compact, branded header.** The logo and **NoteVibe** name stay visible beside the
  active-note dropdown. **+ New** creates a note (shown as **+** in a narrow window).
  The **…** menu contains **Save as** and **Close note**, using the same
  save/discard/cancel prompt as Ctrl+W. There is no second title row or ambiguous note count.
  Both workflows share this header; Escape or a click outside dismisses its menus.
- **Optional line numbers.** Click **42** in the status bar to show or hide the editor's
  line-number gutter. The button is pale when off and solid when on; the choice is
  remembered across restarts. Numbers follow actual lines, not wrapped rows, and stay
  aligned while scrolling, including with Markdown styling.
- **Adjustable text size.** Press **Ctrl++ / Ctrl+-** (Ctrl+= also works), or hold **Ctrl**
  while scrolling the mouse wheel up / down, to enlarge / shrink note text.
  The same commands appear in **File menu → Edit** and the editor's right-click menu,
  with their keyboard shortcuts shown beside them.
  Markdown headings and code scale with it; window controls stay the same size.
  The size is shared by all notes and remembered across restarts (8–48 points).
- **A quiet ink companion.** A larger ink-drop icon overlaps the editor/status-bar seam
  after half a second, with text clearance and a separate click target.
  Once you start editing, and at least one more second has passed, it wakes into a little
  expressive ink sprite. Click it to open AI commands, with a brief acknowledgment
  animation. Hovering gently opens its eyes without a background highlight.
  Windows' animation-effects setting is respected; Copilot itself loads only for
  a submitted AI action, opted-in proactive writing ideas, or qualified, opted-in grouping analysis.
- **Quiet, modern chrome.** System-font controls and native, code-drawn surfaces. Paper's
  serif and Mono's fixed-width document fonts are loaded after the first frame. The sun/moon
  button at the top right switches directly between light and dark appearance; the choice is remembered.
  The compact hamburger menu at the top left groups **New / Open / Save / Save as / Close note**,
  with **Edit** and **Help** submenus and **Settings** below. Menu rows share one alignment;
  keyboard shortcuts stay visible beside file commands.
- **One compact command hub.** Click the **ink companion** at the bottom right (or press Ctrl+K) for an
  **Ask AI** field and selection actions. Without a selection,
  Ask uses the whole note, or creates new text in an empty note. Responses are reviewed before
  replacing text. Opening the hub does not initiate an AI request.
  Menus are built on demand using native shapes, without blur or image assets.
- **Optional, quiet writing ideas.** In **Settings → AI**, enable **Offer proactive writing
  ideas** (off by default). After editing the active note and pausing for **5 seconds**,
  Copilot checks whether one suggestion is genuinely helpful: clearer wording, a request
  missing a deadline, or translation when languages appear accidentally mixed.
  Names, code, quotations and intentionally bilingual writing should not trigger translation.
  Only a positively qualified, text-grounded idea appears as a **lightbulb, exclamation or
  sparkle badge**, chosen randomly, on the ink companion. Click it to read the idea; nothing
  opens or edits your note automatically. **Copy idea** or **Dismiss** it; translation ideas
  offer **Review translation**, using the existing accept/reject workflow.
  Editing again, switching notes or starting a manual AI action clears stale ideas.
  Background analysis runs at most once per minute, only after edits, for active notes with
  at least 24 non-padding characters and at most 16,000 total characters. It sends note text
  to Copilot, never uses web search,
  and never reads unopened notes. Turning the option off cancels pending analysis and
  clears its badge. With this option enabled, the runtime also warms in the background
  after the first frame, without sending note text. Badge animations respect Windows'
  animation-effects setting. These are AI suggestions, not verified facts.
- **Everyday editing and search.** Right-click the editor or open **File menu → Edit**
  for **Undo / Cut / Copy / Paste / Delete / Find / Find next / Find previous / Select all**.
  Commands act on the note's selection, including whitespace, and text changes can be undone.
  **Ctrl+F** opens a compact find bar for the active note, with a match count and optional
  **Match case**. Search wraps in both directions and scrolls the selected match into view.
  Press **Enter / Shift+Enter** in the search field for next / previous, or **Escape** to close.
  Replace, Go to, Time/Date, formatting, web search, and font-selection commands are not included.

## Copilot

NoteVibe uses the official [Copilot SDK for Rust](https://github.com/microsoft/copilot-sdk/tree/main/rust)
(`copilot-sdk` crate) and hosts the Copilot runtime **in-process**. The runtime library ships in
`copilot-runtime\` next to `notevibe.exe` and loads on the first AI action by default, so it never slows
startup and no child `copilot.exe` process is started.

Sign-in reuses what you already have, in this order: the `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or
`GITHUB_TOKEN` environment variables, then the `copilot login` or `gh auth login` credentials stored
in Windows Credential Manager. Tokens are only held in memory. Set `NOTEVIBE_MODEL` to choose a
model.

In **File menu → Settings → AI**, enable **Allow AI internet search** to let Copilot
search the web and read web pages when helpful. It is off by default, remembered across
restarts, and applies to new AI requests. Search queries may include text from your note.
Only web search and page reading are enabled; AI file access and shell commands remain
disabled. Opening Settings or changing this option does not start Copilot.

In **Settings → AI**, **Suggest groups while browsing recent notes** is separately opt-in
and off by default. After repeated deliberate clicks or scrolling in the note chooser
covering at least three notes, Copilot can analyze up to 12 titles you have actually seen,
after a short quiet pause.
Only note IDs and visible titles are sent: never paths or unopened note contents.
Analysis is rate-limited to once a minute and requires fresh browsing; weak ideas are
discarded. A quiet **Idea** badge shows that advice is available; click it to reveal the
proposed group and related titles, then **Copy idea** or **Dismiss**. No notes are moved,
renamed, edited or grouped automatically. Disabling the setting clears pending advice.
Startup and merely opening the chooser do not start grouping analysis or load Copilot.

## Keyboard

| Keys | Action |
| --- | --- |
| Ctrl+T / Ctrl+N | New note |
| Ctrl+O | Open (or drop files on the window) |
| Ctrl+S / Ctrl+Shift+S | Save / Save as |
| Ctrl+W | Close note |
| Ctrl+Shift+T | Restore all previous notes |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous note |
| Ctrl+Shift+M | Toggle Markdown styling |
| Ctrl++ / Ctrl+- (also Ctrl+=) | Increase / decrease text size |
| Ctrl+Z | Undo |
| Ctrl+X / Ctrl+C / Ctrl+V | Cut / copy / paste |
| Delete / Ctrl+A | Delete selection or next character / select all |
| Ctrl+F | Find in the active note |
| F3 / Shift+F3 | Find next / previous (wraps) |
| Ctrl+K | Open / close AI commands |
| Ctrl+Enter / Esc | Accept / reject an AI suggestion |

Unsaved text is kept across restarts in `%APPDATA%\NoteVibe` (`session.json` plus `tabs\*.txt`),
so closing the window never loses work.
Changed files are autosaved every **5 seconds** by default. In **File menu → Settings**,
turn autosave on or off and set its interval in seconds (minimum 1). Untitled notes keep
recovery backups without prompting for a filename, even when autosave is off.
The blue dot means **Unsaved changes**. After the autosave interval, an untitled note's
dot becomes pale blue and its tooltip says **Saved as an unnamed draft**. Editing it
turns the dot blue again; saving to a named file clears it. Recovery backups may be
written sooner, independently of autosave.
Settings also includes an **About NoteVibe** version link to this repository.
Choose **File menu → Help → Check for updates** (also available in Settings) to check the
latest stable GitHub release and compare it with your installed version. **Help → GitHub releases**
opens the release history in your browser. Close the updates window with its close button,
Escape or a click outside; an in-progress check or download continues in the background.
When a newer version is available, click
**Update to …** to download and verify the Windows x64 installer's SHA-256 checksum,
then open the installer. Follow its prompts, close NoteVibe when asked, and relaunch
after installation. Notes and settings are kept; the installer updates the current
application directory, including for portable copies, and includes the Copilot runtime.
Checks and downloads run in the background only when requested, never at startup.
Network, release-format, download, and checksum errors are shown with a retry option;
unverified installers are never launched. Updates require internet access to GitHub
and its release-download hosts.
Under **Default app**, click **Choose defaults in Windows** to register NoteVibe for
`.txt` and `.md` and open Windows Settings. Choose NoteVibe for each extension there;
the app does not override Windows' protected default-app choices. The installer also
registers these file types, and the Settings action works with portable copies.

## Build

CI builds NoteVibe on GitHub Actions (`.github/workflows/build.yml`): clippy, a release build,
tests, the `NoteVibe-windows-x64` artifact (`notevibe.exe` plus `copilot-runtime\`),
and the `NoteVibe-windows-x64-installer` artifact.

Every successful push to `main` (including merged pull requests) also publishes a
[GitHub release](https://github.com/iricigor/NoteVibe/releases) tagged `build-N`, where `N` is
the workflow run number, with generated release notes and a `NoteVibe-windows-x64.zip` download.
Releases also include `NoteVibe-0.1.N-windows-x64-setup.exe`, a per-user Windows installer
with a Start menu shortcut, an optional desktop shortcut, and an uninstaller.
It includes the Copilot runtime and does not require administrator privileges.
The installer follows Windows' light/dark appearance and uses NoteVibe's red "N"
as its setup executable icon.
The executable embeds NoteVibe's red "N" icon at multiple sizes, so Windows displays it
in Explorer, installed shortcuts, and the uninstaller without a separate icon file.
Pull request builds and manual runs produce both artifacts but do not publish releases.
CI uses the package's major/minor version plus the workflow run number (`0.1.N`) for
both the Settings build version and the installer. Local builds use the package version
unless `NOTEVIBE_BUILD_VERSION` is set; pass the same version as `/DAppVersion` to Inno Setup.

```powershell
gh run download --repo iricigor/NoteVibe --name NoteVibe-windows-x64 --dir dist\NoteVibe
.\dist\NoteVibe\notevibe.exe
```

To build locally you need Rust 1.94+ and the MSVC build tools: `cargo build --locked --release`.
The installer is built with Inno Setup 6.7.4 or later using `packaging\notevibe.iss`,
after staging the executable and runtime in `dist\NoteVibe` and the generated app
icon in `dist\notevibe.ico` (outside the installed app's files). To find the icon
from the exact local build without guessing Cargo's build-directory hash:

```powershell
$buildOutput = & cargo build --locked --release --message-format=json,json-render-diagnostics
if ($LASTEXITCODE -ne 0) { throw 'Building NoteVibe failed' }
$icons = @($buildOutput | ForEach-Object {
    $message = $_ | ConvertFrom-Json
    if ($message.reason -eq 'build-script-executed') {
        $icon = Join-Path $message.out_dir 'notevibe.ico'
        if (Test-Path $icon) { $icon }
    }
})
if ($icons.Count -ne 1) { throw 'Expected exactly one generated NoteVibe icon' }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item $icons[0] dist\notevibe.ico
& 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe' packaging\notevibe.iss
if ($LASTEXITCODE -ne 0) { throw 'Building the installer failed' }
```

CI always downloads Inno Setup **6.7.4** from its official GitHub release, verifies
the pinned SHA-256 checksum, and uses that exact compiler rather than a runner's
preinstalled version. Compiler upgrades require updating both the download URL and
checksum. This verification does not code-sign NoteVibe or remove SmartScreen warnings.

## Diagnostics

NoteVibe uses egui's wgpu renderer by default; it does not require OpenGL or Mesa.
On Windows, wgpu can use Direct3D 12 with a compatible hardware adapter or Microsoft's
Basic Render Driver (CPU/software rendering), verified on Hyper-V.
For troubleshooting, set `$env:WGPU_BACKEND = 'dx12'` before launching to restrict
backend selection to Direct3D 12. Normal launches do not require this override.

- `notevibe.exe --startup-log` appends process start → first painted frame timings to
  `%LOCALAPPDATA%\NoteVibe\startup.log` (`--exit-after-first-frame` measures and exits).
  It also records the selected wgpu adapter and backend in `notevibe.log`.
- `notevibe.exe --ai-selftest [formal|rewrite|shorter|"your request"]` starts the in-process
  Copilot runtime, signs in, runs two actions and prints timings.
- `notevibe.exe --native-frame` (or `NOTEVIBE_NATIVE_FRAME=1`) uses the standard Windows title bar.
- Errors are logged to `%LOCALAPPDATA%\NoteVibe\notevibe.log`.
