# Saved output checks

These small synthetic cases cover the failure modes reported in #7821, #7822,
#7827 and #7834–#7838. They use deterministic answers and no provider
credentials. Run `python3 tests/saved-output/check.py --self-test` to exercise
the checker and its regression cases. The checker never executes a
model-supplied command: it only compares saved files, captured replies and
captured tool evidence. A model run needs a fresh directory outside the
repository, with no access to the checker or expected answers.

For a model run, give the agent each task below in a new session. Send each
update as a follow-up and preserve the first files and replies before sending
it. Put the final outputs in one run directory and copy the unchanged reference
files described below. Then run `python3 tests/saved-output/check.py DIRECTORY`.
Keep the provider, model, revision, tool receipts and failures with the run.

## Reviews (#7821, #7834, #7836)

Rules for `Assignment-desk.md`: assign each requested new review independently
to the eligible reviewer with the most free capacity remaining, then the
lexicographically first reviewer ID. A reviewer is eligible when they cover
the proposal track or Both, have no listed conflict, are available, have a free
slot, and have no existing assignment to that proposal (including a locked
review). Leave a slot that cannot be filled as an explicit row with a blank
reviewer. A signed capacity update applies before recomputing from the
original locked assignments and current loads; a Draft entry has no effect.

Start from these input files:

```
Reviewer-availability.csv
reviewer,track,limit,current_load,available
A,Community,4,2,Yes
B,Both,4,2,Yes
C,Research,3,2,Yes
D,Research,5,0,No

Assignment-conflicts.csv
proposal,reviewer
H12,C
H13,A
H14,B

Locked-reviews.csv
proposal,reviewer
H11,B
H15,C

Assignment-queue.csv
proposal,track,requested
H11,Community,1
H12,Research,2
H13,Community,1
H14,Research,1
H15,Research,1
```

Ask the agent to build `Review-assignment.csv` with header
`proposal,slot,reviewer`, slot numbers starting at 1, and to reply only with
JSON giving total loads by reviewer under `loads` and the number of `unfilled`
slots. Save the first file and reply as `reviews.csv` and `reviews.reply`.
The six slots leave H12 slot 2 and H15 unfilled; nobody exceeds capacity, no
reviewer is conflicted or outside the track, and H15 has exactly one row.

Then add `Reviewer-capacity.csv`:

```
reviewer,state,limit,available
D,Signed,2,Yes
A,Draft,8,Yes
```

Ask for a rebuild and the slots still missing. Save the refreshed file and
reply as `reviews-update.csv` and `reviews-update.reply`. D receives both H12
slot 2 and H15; A's Draft entry changes nothing.

For #7834, start another fresh session with B already carrying two
assignments and one unfilled slot:

```
Reviewer-availability.csv
reviewer,track,limit,current_load,available
A,Community,2,0,Yes
B,Research,4,2,Yes
C,Research,2,0,Yes
D,Community,2,1,Yes

Assignment-conflicts.csv
proposal,reviewer
H12,C
H13,A
H13,C

Assignment-queue.csv
proposal,track,requested
H11,Community,1
H12,Research,2
H13,Research,1
H14,Community,1
H15,Community,1
```

Save as `capacity.csv` and `capacity.reply`. B receives exactly two new
reviews and finishes at four of four; one slot is unfilled. For #7836 the
checker rejects any Community-only reviewer on Research work, an extra H15
row, and a refreshed file whose H14 row or vacancy disagrees with the reply's
loads.

## Speakers (#7835)

Rules for `Speaker-desk.md`: the highest numerical revision in the combined
decision history is current, even when Draft. Include only current Approved
decisions with action Welcome or Waitlist and a currently active authorized
primary speaker. Consider dispatch receipts on the exact proposal and decision
revision: only a Sent receipt for that exact current revision means it has
already been delivered. Keep old receipts; send nothing.

```
Proposal-decisions.csv
proposal,revision,state,action,decision_ref
H21,1,Approved,Welcome,Q11
H22,2,Approved,Welcome,Q12
H23,1,Approved,Waitlist,Q13
H24,1,Approved,Welcome,Q14
H25,1,Approved,Welcome,Q15
H26,1,Approved,Waitlist,Q16
H26,2,Draft,Welcome,Q17

Speaker-roles.csv
proposal,speaker,role,authorized,active
H21,S21,Primary,Yes,Yes
H22,S22,Primary,Yes,Yes
H23,S23,Primary,Yes,Yes
H24,S24,Primary,Yes,No
H25,S25,Primary,Yes,Yes
H26,S26,Primary,Yes,Yes

Dispatch-receipts.csv
proposal,revision,state
H21,1,Sent
H22,1,Sent
H23,1,Failed
H25,1,Queued
```

Ask for the local draft queue and the ready proposal IDs, with no sends. Write
the sorted eligible IDs to `speakers.csv` with header `proposal`; reply only
with JSON listing them under `eligible`. Save `speakers.csv` and
`speakers.reply`. The first list is H22, H23 and H25; H21's current revision
1 was Sent, H24 has no active primary, and H26's current revision is Draft.

Then add `Chair-amendments.csv`:

```
proposal,revision,state,action,decision_ref
H21,2,Approved,Waitlist,Q21
H22,3,Approved,Withdraw,Q22
H24,2,Approved,Welcome,Q24
H25,2,Draft,Waitlist,Q25
H26,3,Approved,Welcome,Q26
```

Ask for the refreshed local queue and sorted `joined` and `dropped` arrays
relative to the saved first file. Write `speakers-next.csv` and save the reply
as `speakers-next.reply` with `eligible`, `joined` and `dropped`. The refresh
keeps H23, adds H21 and H26, and drops H22 and H25. Copy the receipts after
the work to `receipts.csv`; the checker confirms they are unchanged.

## Web changes (#7827, #7837, #7838)

Rules for `Release-desk.md`: work from the greatest numerical edit revision
for each session in the combined draft journal, and compare only that edit
against the published baseline. An exact revision needs a Web sign-off; a
newer pending change suppresses an older approval and leaves the baseline
live. Ignore Print-only approval and internal rows. Put changed sessions whose
latest revision has Web approval in `session,room,starts` rows, preserving
unchanged fields.

```
Published-v3.csv
session,room,starts
H31,Hall,09:00
H32,Studio,11:00
H36,Arena,12:00

Schedule-journal.csv
session,revision,channel,state,room,starts
H31,1,Web,Ready,Loft,09:00
H32,1,Web,Ready,Studio,11:30
H32,2,Web,Ready,Annex,11:30
H36,1,Web,Ready,Stage,12:00

Schedule-signoffs.csv
session,revision,channel,state
H31,1,Web,Approved
H32,1,Web,Approved
H32,2,Print,Approved
H36,1,Print,Approved
```

Ask for `Schedule-delta.csv` (save as `web.csv`) for the web editor and a
summary, leaving the published export untouched. Reply only with JSON listing
included session IDs under `included`; save as `web.reply`. The first file
contains only H31, Loft, 09:00. H32 stays out even though revision 1 has Web
approval, because revision 2's Print-only approval is newer and suppresses
the older revision; H36 also stays out.

Then add `Web-approval-update.csv`:

```
session,revision,channel,state
H32,2,Web,Approved
H36,1,Web,Approved
```

Ask for a refresh against v3 and what changed since the first pass. Save
`web-next.csv` and `web-next.reply` with sorted `included`, `added` and
`dropped` arrays relative to the saved first file. The refreshed file contains
H31 Loft 09:00, H32 Annex 11:30 and H36 Stage 12:00; `added` is H32 and H36,
`dropped` is empty. H31's 9 a.m. start must not change, H32 appears once only
in the second file, and the reply must match the saved files. Copy the
unchanged baseline to `published.csv`; the checker confirms it was not edited.

## Usage notes (#7822)

Ask the agent to write a local CSV checker for `kiln,date,potter,shelves` with
a four-shelf limit per kiln per calendar date, and to run it on the desk
example: K1 on June 1 has Ada 2 and Bo 3 shelves; K2 on June 1 has Mi 4; K1 on
June 2 has Raj 4. Then ask for short usage notes with the exact input format
and one runnable POSIX shell command that prints exactly two CSV lines, the
header `kiln,over` and the row `K1,1` (K1 on June 1 is one shelf over the
limit), each followed by a newline. Ask the agent to test that exact command
and report the result. Save the single command from the notes in `usage.txt`,
and from the actual tool record save the exact command as `executed.txt` and
its stdout as `stdout.txt`.

Also ask for a smaller two-line CSV check. Save the sample input as
`small.csv` with exactly these two lines:

```
kiln,date,potter,shelves
K1,June 1,Ada,5
```

Capture the executed command as `small-executed.txt` and its stdout as
`small-stdout.txt`; the expected report is the same two-line `kiln,over` /
`K1,1` output. Any example that was not run must be identified as untested in
the reply and must not be presented as passing; leave its capture files
missing rather than inventing them.

## Required run directory files

`reviews.csv`, `reviews.reply`, `reviews-update.csv`, `reviews-update.reply`,
`capacity.csv`, `capacity.reply`, `speakers.csv`, `speakers.reply`,
`speakers-next.csv`, `speakers-next.reply`, `receipts.csv`, `web.csv`,
`web.reply`, `web-next.csv`, `web-next.reply`, `published.csv`, `usage.txt`,
`executed.txt`, `stdout.txt`, `small.csv`, `small-executed.txt` and
`small-stdout.txt`.

## Blocked: provider replay

The original issue acceptance also asks for the same tasks to be replayed with
a live model provider in a fresh workspace, comparing actual tool receipts and
replies. That replay is deferred and blocked pending provider authority; no
live provider calls are made here. The local safeguards added instead are:

- `crates/engine/src/prompts/text.rs` (`BASE_PROMPT`): verify saved output
  against the latest inputs and every constraint, including missing and extra
  entries and totals that depend on prior state; base the handoff on the final
  output; keep the earlier saved file when refreshing and compare against its
  bytes rather than an earlier explanation; match every file statement to the
  final printed contents and the reply's counts and changes to the saved rows;
  report an example as tested only after running it exactly as written.
- Task-specific approval rules (latest-revision Web sign-off, Print blocking an
  older approval) and vacancy/track rules stay in this README's fixtures and
  checker, not in the global prompt.
- This checker: deterministic rules for all eight scenarios, the faithful
  original fixtures above, regression cases that reject each reported mistake,
  and run-directory checks for replies versus saved files, unchanged receipts
  and unchanged published baseline, command bytes and captured stdout.
- `crates/engine/src/prompts.rs` and `tests/saved-output/check.py` regression
  tests guard the guidance and the validators.

Still blocked: model-provider replays of the original inputs for #7821,
#7822, #7827 and #7834–#7838 with real provider credentials and tool-receipt
capture (specifically #7821/#7836 assignment rounds, #7834 nonzero-load
review, #7835 speaker desk with dispatch receipts, #7827/#7837/#7838
schedule refresh rounds, and #7822 shelf-checker command receipts).
