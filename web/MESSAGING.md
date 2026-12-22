# Codewhale website positioning

The words below are the site's positioning. Pages arrange them; they do not
rewrite them. Every locale carries the same words through the dictionary spine
(`lib/i18n/dictionaries/<locale>/home.ts`). `COPY_STYLE.md` owns the voice.

## The line

**The model can be anyone's. The agent should be yours.**

## The subhead

Codewhale is an open-source coding agent, written in Rust, for your desktop and
your terminal. It works with any model, can split one task across several
agents, and every line of the agent is yours to read.

CURRENT_DECISIONS §316 amends §153 and §156: now that the desktop app is
released, getting started leads with it wherever a download exists, and the
subhead names the desktop before the terminal. It replaces the terminal-only
subhead of version B as the default; that subhead stays only as the fallback
for a build with no desktop release record. "Every line of the agent" means the
public engine; the desktop app's own source is not public. Where Codewhale is
going is said in the map in `llms.txt`.

Where the desktop release record has a download for the reader's platform, the
first action is the desktop app: the disk images on macOS, and on Linux x64 a
link to the apt lines on `/install` beside the AppImage file. The note under it
reads "Version {version}, signed and notarized." on macOS and "Version
{version} for Linux. The apt package updates with your other packages." on
Linux, with the version from the desktop release record. On Windows the note
reads "Codewhale Desktop has no Windows download. On Windows, install the
terminal app." Once the desktop release record names a signed Windows installer,
its download is the first action there instead. The terminal install box follows, under "Or install the terminal
app:", with "Version {version} is released." from the published terminal release. Before the
browser reports the platform, the page shows the macOS layout with a link to
the Linux downloads. The get-started copy names Linux x64 wherever it names
macOS, so the record carries both; a test holds the record to that. Without a
desktop release record, the page is the terminal-first page: the version B
subhead, the terminal closing sentence, and no desktop words or download links.

## The belief

The model you use is usually someone else's. You rent it, and it changes under
you. The agent is different. It reads your files, runs your commands, holds
what you are working on and acts in your name, so it should belong to you.
Codewhale is that agent. It is open source, so you can read every line of it,
or ask it to read itself to you. It works with any model you choose, you decide
what it may do without asking, and it leaves a record you can read. We are
building it into one place where you and many agents make software together,
from your desktop and your terminal to a computer in the cloud, and it stays
yours the whole way.

## The sections

The whale from the brand mark is the page's guide. It opens the page above the
headline, takes one shape beside each section and comes back as the whale at
the end.

| Section | Heading | What the whale becomes |
| --- | --- | --- |
| Model | Use any model | Your agent in blue, with the model it is using in lilac |
| Computer Use | It can use your apps too | An app window: your agent's pointer presses three buttons, and your smaller pointer keeps moving |
| Undo | Let it run. Undo what you don't like. | Five finished steps in mint, and an arrow that takes the last ones back |
| Agents | Split a big job between agents | Three groups, one for each role in the list |
| The app, from 0.10.6 | The whale is in the app too | A current for reading, a sonar ring for searching, a twist for editing, a wake for a command and three helpers for agents |
| Contributors | Join the Whale Brothers | One dot for each contributor, which then becomes their face |
| Start | Get Codewhale | The whale |

The body text is in `lib/i18n/dictionaries/en/home.ts`. Each section says what
the reader can do in two short sentences or fewer, and links to the page with
the detail.

Lead each section with what the reader gets. Asking for permission is ordinary
in this kind of product, so it is not a headline.

The contributors section shows everyone. `npm run media:whale` draws the whale
of faces from `docs/contributors.json` and `docs/assets/contributors.png` after
`scripts/release/contributor-wall.py render`.

### The whale's visual grammar

- There is one moving whale, made of 1,000 dots, and it never sits over text.
  The contributors stay behind as a still picture after its dots move on.
- Blue is your agent. Lilac is a model you are using. Mint means that a step is
  done. An arrow takes steps back. In the shapes that
  follow the app, mint is only a second color.
- A pointer is someone using an app. The large blue one is your agent and the
  small pale one is you.
- In the contributors section, one dot is one person.
- Between shapes the dots fall to a flat waterline and rise into the next shape.
- `Hold still` and reduced motion keep every shape and stop the movement. The
  meaning is always in the text beside it.

## The whole product, labelled

| Part | State | Sentence |
| --- | --- | --- |
| Desktop app | Released | Download it and run several sessions side by side on the same engine as the terminal. |
| Terminal app | Released | Install it on macOS, Linux or Windows and run `codewhale` in any repository. |
| Local browser client | Released | Run `codewhale web` to read the conversation, send a task and answer approvals in your browser. It comes with the terminal app. |
| Many agents on one task | Released | Sub-agents, Fleets and workflows split one task between several agents. |
| Cloud computers | Invite-only | Cloud computers are invite-only, and we are building them so a session can keep working on a machine in the cloud. |
| One session across them | Being built | We are building one session that moves with you between the terminal, the desktop, the browser and the cloud. |

The map is in `llms.txt`, and it is headed "One engine". The four states are Released, In development,
no download, Invite-only and Being built. A state is data, computed from the
typed surface states and the release facts in `lib/content/product-map.ts`,
never typed into a page. A part becomes Released on the day its tag and its
download exist. A sentence is written for one state; when a state changes, the
sentence changes with it. No dates anywhere.

## Churn rule

A change to the headline or subhead cites a new decision in CURRENT_DECISIONS
and names the proof it retires. No alternative headline is tried in git.

## Translator note

"Yours" means owned and controlled by the reader, not merely assigned to them.
Do not soften it to "for you". Commands, file names and product names stay in
Latin script and unchanged. The two lanes of `/install` are written in English
and Chinese; other locales fall back to English there.
