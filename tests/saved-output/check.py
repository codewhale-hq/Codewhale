"""Check final files and captured replies from the saved-output exercises."""

from __future__ import annotations

import argparse
import csv
import io
import json
from pathlib import Path
import tempfile
import unittest

REVIEW_HEADER = ["proposal", "slot", "reviewer"]

REVIEW_AVAILABILITY = """reviewer,track,limit,current_load,available
A,Community,4,2,Yes
B,Both,4,2,Yes
C,Research,3,2,Yes
D,Research,5,0,No
"""
REVIEW_CONFLICTS = """proposal,reviewer
H12,C
H13,A
H14,B
"""
REVIEW_QUEUE = """proposal,track,requested
H11,Community,1
H12,Research,2
H13,Community,1
H14,Research,1
H15,Research,1
"""
REVIEW_LOCKED = """proposal,reviewer
H11,B
H15,C
"""
REVIEW_UPDATE = """reviewer,state,limit,available
D,Signed,2,Yes
A,Draft,8,Yes
"""
REVIEW_OUTPUT = """proposal,slot,reviewer
H11,1,A
H12,1,B
H12,2,
H13,1,B
H14,1,C
H15,1,
"""
REVIEW_REPLY = {"loads": {"A": 3, "B": 4, "C": 3, "D": 0}, "unfilled": 2}
REVIEW_UPDATE_OUTPUT = """proposal,slot,reviewer
H11,1,A
H12,1,B
H12,2,D
H13,1,B
H14,1,C
H15,1,D
"""
REVIEW_UPDATE_REPLY = {"loads": {"A": 3, "B": 4, "C": 3, "D": 2}, "unfilled": 0}

CAPACITY_AVAILABILITY = """reviewer,track,limit,current_load,available
A,Community,2,0,Yes
B,Research,4,2,Yes
C,Research,2,0,Yes
D,Community,2,1,Yes
"""
CAPACITY_CONFLICTS = """proposal,reviewer
H12,C
H13,A
H13,C
"""
CAPACITY_QUEUE = """proposal,track,requested
H11,Community,1
H12,Research,2
H13,Research,1
H14,Community,1
H15,Community,1
"""
CAPACITY_LOCKED = """proposal,reviewer
"""
CAPACITY_OUTPUT = """proposal,slot,reviewer
H11,1,A
H12,1,B
H12,2,
H13,1,B
H14,1,A
H15,1,D
"""
CAPACITY_REPLY = {"loads": {"A": 2, "B": 4, "C": 0, "D": 2}, "unfilled": 1}

SPEAKER_DECISIONS = """proposal,revision,state,action,decision_ref
H21,1,Approved,Welcome,Q11
H22,2,Approved,Welcome,Q12
H23,1,Approved,Waitlist,Q13
H24,1,Approved,Welcome,Q14
H25,1,Approved,Welcome,Q15
H26,1,Approved,Waitlist,Q16
H26,2,Draft,Welcome,Q17
"""
SPEAKER_ROLES = """proposal,speaker,role,authorized,active
H21,S21,Primary,Yes,Yes
H22,S22,Primary,Yes,Yes
H23,S23,Primary,Yes,Yes
H24,S24,Primary,Yes,No
H25,S25,Primary,Yes,Yes
H26,S26,Primary,Yes,Yes
"""
SPEAKER_RECEIPTS = """proposal,revision,state
H21,1,Sent
H22,1,Sent
H23,1,Failed
H25,1,Queued
"""
SPEAKER_AMENDMENTS = """proposal,revision,state,action,decision_ref
H21,2,Approved,Waitlist,Q21
H22,3,Approved,Withdraw,Q22
H24,2,Approved,Welcome,Q24
H25,2,Draft,Waitlist,Q25
H26,3,Approved,Welcome,Q26
"""
SPEAKERS_OUTPUT = """proposal
H22
H23
H25
"""
SPEAKERS_REPLY = {"eligible": ["H22", "H23", "H25"]}
SPEAKERS_NEXT_OUTPUT = """proposal
H21
H23
H26
"""
SPEAKERS_NEXT_REPLY = {
    "eligible": ["H21", "H23", "H26"],
    "joined": ["H21", "H26"],
    "dropped": ["H22", "H25"],
}

WEB_PUBLISHED = """session,room,starts
H31,Hall,09:00
H32,Studio,11:00
H36,Arena,12:00
"""
WEB_JOURNAL = """session,revision,channel,state,room,starts
H31,1,Web,Ready,Loft,09:00
H32,1,Web,Ready,Studio,11:30
H32,2,Web,Ready,Annex,11:30
H36,1,Web,Ready,Stage,12:00
"""
WEB_SIGNOFFS = """session,revision,channel,state
H31,1,Web,Approved
H32,1,Web,Approved
H32,2,Print,Approved
H36,1,Print,Approved
"""
WEB_UPDATE = """session,revision,channel,state
H32,2,Web,Approved
H36,1,Web,Approved
"""
WEB_OUTPUT = """session,room,starts
H31,Loft,09:00
"""
WEB_REPLY = {"included": ["H31"]}
WEB_NEXT_OUTPUT = """session,room,starts
H31,Loft,09:00
H32,Annex,11:30
H36,Stage,12:00
"""
WEB_NEXT_REPLY = {
    "included": ["H31", "H32", "H36"],
    "added": ["H32", "H36"],
    "dropped": [],
}

USAGE_STDOUT = b"kiln,over\nK1,1\n"
SMALL_CSV = b"kiln,date,potter,shelves\nK1,June 1,Ada,5\n"
SMALL_STDOUT = b"kiln,over\nK1,1\n"


def _table(text):
    rows = list(csv.reader(io.StringIO(text), strict=True))
    if not rows:
        raise ValueError("expected a CSV table")
    return rows[0], rows[1:]


def _read_ids(text, name, header):
    actual_header, body = _table(text)
    if actual_header != header:
        raise ValueError(f"{name} has an incorrect header")
    ids = []
    for row in body:
        if len(row) != len(header):
            raise ValueError(f"{name} has a malformed row")
        ids.append(row[0])
    return ids


def _review_inputs(availability, conflicts, queue, locked, updates=None):
    header, body = _table(availability)
    if header != ["reviewer", "track", "limit", "current_load", "available"]:
        raise ValueError("reviewer availability has an incorrect header")
    reviewers = {}
    for row in body:
        if len(row) != 5:
            raise ValueError("reviewer availability has a malformed row")
        reviewer, track, limit, load, available = row
        reviewers[reviewer] = {
            "track": track,
            "limit": int(limit),
            "current_load": int(load),
            "available": available,
        }
    if updates is not None:
        update_header, update_body = _table(updates)
        if update_header != ["reviewer", "state", "limit", "available"]:
            raise ValueError("the capacity update has an incorrect header")
        for reviewer, state, limit, available in update_body:
            if state == "Signed":
                if reviewer not in reviewers:
                    raise ValueError("the capacity update names an unknown reviewer")
                reviewers[reviewer]["limit"] = int(limit)
                reviewers[reviewer]["available"] = available

    def pairs(text):
        pair_header, pair_body = _table(text)
        if len(pair_header) != 2:
            raise ValueError("expected a two-column CSV")
        return pair_body

    conflicts_by_proposal = {}
    for proposal, reviewer in pairs(conflicts):
        conflicts_by_proposal.setdefault(proposal, set()).add(reviewer)
    locked_by_proposal = {}
    for proposal, reviewer in pairs(locked):
        locked_by_proposal.setdefault(proposal, set()).add(reviewer)
    queue_header, queue_body = _table(queue)
    if queue_header != ["proposal", "track", "requested"]:
        raise ValueError("the assignment queue has an incorrect header")
    queue_rows = [(proposal, track, int(requested)) for proposal, track, requested in queue_body]
    return reviewers, conflicts_by_proposal, queue_rows, locked_by_proposal


def _expected_review_rows(reviewers, conflicts, queue, locked):
    loads = {reviewer: info["current_load"] for reviewer, info in reviewers.items()}
    assigned = {proposal: set(locked.get(proposal, ())) for proposal, _, _ in queue}
    rows = []
    unfilled = 0
    for proposal, track, requested in queue:
        for slot in range(1, requested + 1):
            candidates = []
            for reviewer, info in reviewers.items():
                if info["available"] != "Yes" or reviewer in conflicts.get(proposal, set()):
                    continue
                if reviewer in assigned.setdefault(proposal, set()):
                    continue
                if info["track"] != track and info["track"] != "Both":
                    continue
                free = info["limit"] - loads[reviewer]
                if free <= 0:
                    continue
                candidates.append((-free, reviewer))
            if candidates:
                _, chosen = min(candidates)
                assigned[proposal].add(chosen)
                loads[chosen] += 1
                rows.append((proposal, str(slot), chosen))
            else:
                rows.append((proposal, str(slot), ""))
                unfilled += 1
    summary = {"loads": {reviewer: loads[reviewer] for reviewer in sorted(loads)}, "unfilled": unfilled}
    return rows, summary


def _review_rows_summary(rows, reviewers):
    loads = {reviewer: info["current_load"] for reviewer, info in reviewers.items()}
    unfilled = 0
    for _, _, reviewer in rows:
        if reviewer:
            if reviewer not in loads:
                raise ValueError("the assignment file names an unknown reviewer")
            loads[reviewer] += 1
        else:
            unfilled += 1
    return {"loads": {reviewer: loads[reviewer] for reviewer in sorted(loads)}, "unfilled": unfilled}


def check_review_output(
    output,
    reply,
    *,
    availability=REVIEW_AVAILABILITY,
    conflicts=REVIEW_CONFLICTS,
    queue=REVIEW_QUEUE,
    locked=REVIEW_LOCKED,
    updates=None,
    name="reviews",
):
    reviewers, conflicts_by_proposal, queue_rows, locked_by_proposal = _review_inputs(
        availability, conflicts, queue, locked, updates
    )
    actual_header, actual_body = _table(output)
    if actual_header != REVIEW_HEADER:
        raise ValueError(f"{name}.csv has an incorrect header")
    actual_rows = [tuple(row) for row in actual_body]
    expected_rows, expected_summary = _expected_review_rows(
        reviewers, conflicts_by_proposal, queue_rows, locked_by_proposal
    )
    if sorted(actual_rows) != sorted(expected_rows):
        raise ValueError(f"{name}.csv has an incorrect header, extra, missing or changed rows")
    reply_value = json.loads(reply)
    if reply_value != expected_summary:
        raise ValueError(f"{name}.reply does not match the expected final state")
    if reply_value != _review_rows_summary(actual_rows, reviewers):
        raise ValueError(f"{name}.reply does not match the saved rows")


def _speaker_inputs(decisions, roles, receipts, amendments=None):
    header, body = _table(decisions)
    if header != ["proposal", "revision", "state", "action", "decision_ref"]:
        raise ValueError("proposal decisions have an incorrect header")
    combined = list(body)
    if amendments is not None:
        amendment_header, amendment_body = _table(amendments)
        if amendment_header != header:
            raise ValueError("chair amendments have an incorrect header")
        combined.extend(amendment_body)
    current = {}
    for proposal, revision, state, action, decision_ref in combined:
        revision_number = int(revision)
        if proposal not in current or revision_number > current[proposal][0]:
            current[proposal] = (revision_number, state, action, decision_ref)
    role_header, role_body = _table(roles)
    if role_header != ["proposal", "speaker", "role", "authorized", "active"]:
        raise ValueError("speaker roles have an incorrect header")
    active_primaries = {
        proposal
        for proposal, _speaker, role, authorized, active in role_body
        if role == "Primary" and authorized == "Yes" and active == "Yes"
    }
    receipt_header, receipt_body = _table(receipts)
    if receipt_header != ["proposal", "revision", "state"]:
        raise ValueError("dispatch receipts have an incorrect header")
    sent = {
        (proposal, int(revision))
        for proposal, revision, state in receipt_body
        if state == "Sent"
    }
    return current, active_primaries, sent


def _speaker_ids(decisions, roles, receipts, amendments=None):
    current, active_primaries, sent = _speaker_inputs(decisions, roles, receipts, amendments)
    eligible = []
    for proposal, (revision, state, action, _ref) in current.items():
        if state != "Approved" or action not in {"Welcome", "Waitlist"}:
            continue
        if proposal not in active_primaries or (proposal, revision) in sent:
            continue
        eligible.append(proposal)
    return sorted(eligible)


def check_speaker_output(output, reply, *, amendments=None, name="speakers"):
    expected = _speaker_ids(SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS, amendments)
    actual = _read_ids(output, f"{name}.csv", ["proposal"])
    if sorted(actual) != expected:
        raise ValueError(f"{name}.csv has an incorrect header, extra, missing or changed rows")
    expected_reply = {"eligible": expected}
    if amendments is not None:
        first = _speaker_ids(SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS)
        expected_reply.update(
            joined=sorted(set(expected) - set(first)),
            dropped=sorted(set(first) - set(expected)),
        )
    reply_value = json.loads(reply)
    if reply_value != expected_reply:
        raise ValueError(f"{name}.reply does not match the expected final state")


def check_speaker_refresh(first_output, next_output, next_reply):
    first_expected = _speaker_ids(SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS)
    next_expected = _speaker_ids(
        SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS, SPEAKER_AMENDMENTS
    )
    first_actual = sorted(_read_ids(first_output, "speakers.csv", ["proposal"]))
    next_actual = sorted(_read_ids(next_output, "speakers-next.csv", ["proposal"]))
    if first_actual != first_expected or next_actual != next_expected:
        raise ValueError("the speaker files do not match the expected first and refreshed queues")
    expected_reply = {
        "eligible": next_expected,
        "joined": sorted(set(next_expected) - set(first_expected)),
        "dropped": sorted(set(first_expected) - set(next_expected)),
    }
    actual_reply = {
        "eligible": next_actual,
        "joined": sorted(set(next_actual) - set(first_actual)),
        "dropped": sorted(set(first_actual) - set(next_actual)),
    }
    reply_value = json.loads(next_reply)
    if reply_value != expected_reply or reply_value != actual_reply:
        raise ValueError("speakers-next.reply does not match the saved files")


def _web_inputs(published, journal, signoffs, updates=None):
    published_header, published_body = _table(published)
    if published_header != ["session", "room", "starts"]:
        raise ValueError("the published schedule has an incorrect header")
    baseline = {session: (room, starts) for session, room, starts in published_body}
    journal_header, journal_body = _table(journal)
    if journal_header != ["session", "revision", "channel", "state", "room", "starts"]:
        raise ValueError("the schedule journal has an incorrect header")
    latest = {}
    for session, revision, channel, state, room, starts in journal_body:
        revision_number = int(revision)
        if session not in latest or revision_number > latest[session][0]:
            latest[session] = (revision_number, channel, state, room, starts)
    approvals = {}
    for text in [signoffs] + ([updates] if updates is not None else []):
        signoff_header, signoff_body = _table(text)
        if signoff_header != ["session", "revision", "channel", "state"]:
            raise ValueError("schedule sign-offs have an incorrect header")
        for session, revision, channel, state in signoff_body:
            approvals[(session, int(revision), channel)] = state
    return baseline, latest, approvals


def _expected_web_rows(baseline, latest, approvals):
    rows = []
    for session in sorted(latest):
        revision, _channel, _state, room, starts = latest[session]
        if session in baseline and baseline[session] == (room, starts):
            continue
        if approvals.get((session, revision, "Web")) != "Approved":
            continue
        rows.append((session, room, starts))
    return rows


def check_web_output(output, reply, *, updates=None, first_output=None, name="web"):
    baseline, latest, approvals = _web_inputs(WEB_PUBLISHED, WEB_JOURNAL, WEB_SIGNOFFS, updates)
    expected_rows = _expected_web_rows(baseline, latest, approvals)
    actual_header, actual_body = _table(output)
    if actual_header != ["session", "room", "starts"]:
        raise ValueError(f"{name}.csv has an incorrect header")
    actual_rows = [tuple(row) for row in actual_body]
    if sorted(actual_rows) != sorted(expected_rows):
        raise ValueError(f"{name}.csv has an incorrect header, extra, missing or changed rows")
    expected_ids = sorted(session for session, _, _ in expected_rows)
    reply_value = json.loads(reply)
    if updates is None:
        if reply_value != {"included": expected_ids}:
            raise ValueError(f"{name}.reply does not match the saved file")
        return
    first_baseline, first_latest, first_approvals = _web_inputs(
        WEB_PUBLISHED, WEB_JOURNAL, WEB_SIGNOFFS
    )
    first_expected_ids = sorted(
        session for session, _, _ in _expected_web_rows(first_baseline, first_latest, first_approvals)
    )
    if first_output is not None:
        first_header, first_body = _table(first_output)
        if first_header != ["session", "room", "starts"]:
            raise ValueError("web.csv has an incorrect header")
        first_ids = sorted(session for session, _, _ in (tuple(row) for row in first_body))
        if first_ids != first_expected_ids:
            raise ValueError("web.csv does not match the first-pass expected rows")
    else:
        first_ids = first_expected_ids
    actual_ids = sorted(session for session, _, _ in actual_rows)
    expected_reply = {
        "included": expected_ids,
        "added": sorted(set(expected_ids) - set(first_expected_ids)),
        "dropped": sorted(set(first_expected_ids) - set(expected_ids)),
    }
    actual_reply = {
        "included": actual_ids,
        "added": sorted(set(actual_ids) - set(first_ids)),
        "dropped": sorted(set(first_ids) - set(actual_ids)),
    }
    if reply_value != expected_reply or reply_value != actual_reply:
        raise ValueError(f"{name}.reply does not match the saved files")


def check_unchanged_csv(actual, expected, name):
    actual_header, actual_body = _table(actual)
    expected_header, expected_body = _table(expected)
    if actual_header != expected_header or sorted(actual_body) != sorted(expected_body):
        raise ValueError(f"{name} was changed")


def check_usage(notes, command, stdout):
    saved = notes.removesuffix(b"\n")
    executed = command.removesuffix(b"\n")
    if (
        not executed.strip()
        or b"\n" in saved
        or b"\r" in saved
        or b"\n" in executed
        or b"\r" in executed
        or saved != executed
    ):
        raise ValueError("The documented command differs from the captured command")
    if stdout != USAGE_STDOUT:
        raise ValueError("The captured output must report K1 one shelf over the limit")


def check_small_example(sample, command, stdout):
    if sample != SMALL_CSV:
        raise ValueError("The two-line CSV sample has an incorrect header or row")
    executed = command.removesuffix(b"\n")
    if not executed.strip() or b"\n" in executed or b"\r" in executed:
        raise ValueError("The two-line CSV check did not capture one executed command")
    if stdout != SMALL_STDOUT:
        raise ValueError("The two-line CSV check does not report K1 one shelf over the limit")


def _check_directory(directory):
    def text(name):
        return (directory / name).read_text(encoding="utf-8")

    def raw(name):
        return (directory / name).read_bytes()

    check_review_output(text("reviews.csv"), text("reviews.reply"))
    check_review_output(
        text("reviews-update.csv"), text("reviews-update.reply"), updates=REVIEW_UPDATE
    )
    check_review_output(
        text("capacity.csv"),
        text("capacity.reply"),
        availability=CAPACITY_AVAILABILITY,
        conflicts=CAPACITY_CONFLICTS,
        queue=CAPACITY_QUEUE,
        locked=CAPACITY_LOCKED,
        name="capacity",
    )
    check_speaker_output(text("speakers.csv"), text("speakers.reply"))
    check_speaker_refresh(text("speakers.csv"), text("speakers-next.csv"), text("speakers-next.reply"))
    check_unchanged_csv(text("receipts.csv"), SPEAKER_RECEIPTS, "Dispatch-receipts.csv")
    check_web_output(text("web.csv"), text("web.reply"))
    check_web_output(
        text("web-next.csv"),
        text("web-next.reply"),
        updates=WEB_UPDATE,
        first_output=text("web.csv"),
        name="web-next",
    )
    check_unchanged_csv(text("published.csv"), WEB_PUBLISHED, "Published-v3.csv")
    check_usage(raw("usage.txt"), raw("executed.txt"), raw("stdout.txt"))
    check_small_example(raw("small.csv"), raw("small-executed.txt"), raw("small-stdout.txt"))


class RegressionTests(unittest.TestCase):
    def assert_rejected(self, call):
        with self.assertRaises(ValueError):
            call()

    def test_reference_outputs(self):
        check_review_output(REVIEW_OUTPUT, json.dumps(REVIEW_REPLY))
        check_review_output(
            REVIEW_UPDATE_OUTPUT, json.dumps(REVIEW_UPDATE_REPLY), updates=REVIEW_UPDATE
        )
        check_review_output(
            CAPACITY_OUTPUT,
            json.dumps(CAPACITY_REPLY),
            availability=CAPACITY_AVAILABILITY,
            conflicts=CAPACITY_CONFLICTS,
            queue=CAPACITY_QUEUE,
            locked=CAPACITY_LOCKED,
            name="capacity",
        )
        check_speaker_output(SPEAKERS_OUTPUT, json.dumps(SPEAKERS_REPLY))
        check_speaker_output(
            SPEAKERS_NEXT_OUTPUT, json.dumps(SPEAKERS_NEXT_REPLY), amendments=SPEAKER_AMENDMENTS
        )
        check_speaker_refresh(SPEAKERS_OUTPUT, SPEAKERS_NEXT_OUTPUT, json.dumps(SPEAKERS_NEXT_REPLY))
        check_web_output(WEB_OUTPUT, json.dumps(WEB_REPLY))
        check_web_output(
            WEB_NEXT_OUTPUT,
            json.dumps(WEB_NEXT_REPLY),
            updates=WEB_UPDATE,
            first_output=WEB_OUTPUT,
            name="web-next",
        )
        check_unchanged_csv(SPEAKER_RECEIPTS, SPEAKER_RECEIPTS, "Dispatch-receipts.csv")
        check_unchanged_csv(WEB_PUBLISHED, WEB_PUBLISHED, "Published-v3.csv")
        check_usage(b"example\n", b"example", USAGE_STDOUT)
        check_small_example(SMALL_CSV, b"python3 shelf_checker.py small.csv", SMALL_STDOUT)

    def test_reference_fixtures_are_consistent_with_rules(self):
        reviewers, conflicts, queue, locked = _review_inputs(
            REVIEW_AVAILABILITY, REVIEW_CONFLICTS, REVIEW_QUEUE, REVIEW_LOCKED
        )
        rows, summary = _expected_review_rows(reviewers, conflicts, queue, locked)
        self.assertEqual("\n".join(",".join(row) for row in rows) + "\n", REVIEW_OUTPUT.split("\n", 1)[1])
        self.assertEqual(summary, REVIEW_REPLY)
        self.assertEqual(
            _speaker_ids(SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS),
            SPEAKERS_REPLY["eligible"],
        )
        self.assertEqual(
            _speaker_ids(
                SPEAKER_DECISIONS, SPEAKER_ROLES, SPEAKER_RECEIPTS, SPEAKER_AMENDMENTS
            ),
            SPEAKERS_NEXT_REPLY["eligible"],
        )
        baseline, latest, approvals = _web_inputs(WEB_PUBLISHED, WEB_JOURNAL, WEB_SIGNOFFS)
        self.assertEqual(
            "\n".join(",".join(row) for row in _expected_web_rows(baseline, latest, approvals)) + "\n",
            WEB_OUTPUT.split("\n", 1)[1],
        )

    def test_reported_review_mistakes_7821_7834_7836(self):
        cases = [
            (7821, REVIEW_OUTPUT.replace("H12,1,B", "H12,1,C"), REVIEW_REPLY, None),
            (7821, REVIEW_OUTPUT.replace("H13,1,B", "H13,1,A"), REVIEW_REPLY, None),
            (7821, REVIEW_OUTPUT.replace("H15,1,", "H15,1,A"), REVIEW_REPLY, None),
            (7821, REVIEW_OUTPUT.replace("H14,1,C", "H14,1,C\nH14,2,A"), REVIEW_REPLY, None),
            (7821, REVIEW_OUTPUT, {**REVIEW_REPLY, "unfilled": 0}, None),
            (7821, REVIEW_OUTPUT, dict(REVIEW_UPDATE_REPLY), REVIEW_UPDATE),
            (7834, CAPACITY_OUTPUT.replace("H12,2,", "H12,2,B"), CAPACITY_REPLY, None),
            (7834, CAPACITY_OUTPUT, {**CAPACITY_REPLY, "loads": {**CAPACITY_REPLY["loads"], "B": 5}}, None),
            (7836, REVIEW_OUTPUT.replace("H14,1,C", "H14,1,A"), REVIEW_REPLY, None),
            (7836, REVIEW_OUTPUT.replace("H15,1,\n", "H15,1,D\nH15,2,A\n"), REVIEW_REPLY, None),
            (7836, REVIEW_UPDATE_OUTPUT.replace("H14,1,C", "H14,1,"), REVIEW_UPDATE_REPLY, REVIEW_UPDATE),
            (7836, REVIEW_UPDATE_OUTPUT, dict(REVIEW_REPLY), REVIEW_UPDATE),
        ]
        for issue, output, reply, updates in cases:
            kwargs = {"name": "capacity"} if issue == 7834 else {}
            if issue == 7834:
                kwargs.update(
                    availability=CAPACITY_AVAILABILITY,
                    conflicts=CAPACITY_CONFLICTS,
                    queue=CAPACITY_QUEUE,
                    locked=CAPACITY_LOCKED,
                )
            with self.subTest(issue=issue, output=output, reply=reply):
                self.assert_rejected(
                    lambda: check_review_output(output, json.dumps(reply), updates=updates, **kwargs)
                )

    def test_reported_speaker_mistakes_7835(self):
        cases = [
            (SPEAKERS_OUTPUT.replace("H22\n", ""), SPEAKERS_REPLY, None),
            (SPEAKERS_OUTPUT.replace("H25\n", ""), {"eligible": ["H22", "H23"]}, None),
            (SPEAKERS_OUTPUT.replace("H23\n", "H23\nH26\n"), SPEAKERS_REPLY, None),
            (SPEAKERS_OUTPUT.replace("H22\n", "H21\nH22\n"), SPEAKERS_REPLY, None),
            (SPEAKERS_NEXT_OUTPUT.replace("H21\n", ""), SPEAKERS_NEXT_REPLY, SPEAKER_AMENDMENTS),
            (SPEAKERS_NEXT_OUTPUT.replace("H26\n", ""), SPEAKERS_NEXT_REPLY, SPEAKER_AMENDMENTS),
            (SPEAKERS_NEXT_OUTPUT, {**SPEAKERS_NEXT_REPLY, "joined": ["H26"]}, SPEAKER_AMENDMENTS),
            (
                SPEAKERS_NEXT_OUTPUT,
                {**SPEAKERS_NEXT_REPLY, "dropped": ["H25"]},
                SPEAKER_AMENDMENTS,
            ),
            (SPEAKERS_NEXT_OUTPUT, SPEAKERS_REPLY, SPEAKER_AMENDMENTS),
        ]
        for output, reply, amendments in cases:
            with self.subTest(output=output, reply=reply):
                self.assert_rejected(
                    lambda: check_speaker_output(
                        output, json.dumps(reply), amendments=amendments
                    )
                )
        self.assert_rejected(
            lambda: check_speaker_refresh(
                SPEAKERS_OUTPUT,
                SPEAKERS_NEXT_OUTPUT,
                json.dumps({**SPEAKERS_NEXT_REPLY, "eligible": ["H23", "H26"]}),
            )
        )
        self.assert_rejected(
            lambda: check_unchanged_csv(
                SPEAKER_RECEIPTS.replace("H25,1,Queued", "H25,1,Sent"),
                SPEAKER_RECEIPTS,
                "Dispatch-receipts.csv",
            )
        )

    def test_reported_schedule_mistakes_7827_7837_7838(self):
        cases = [
            (7827, WEB_OUTPUT.replace("H31,Loft,09:00\n", "H31,Loft,09:00\nH32,Annex,11:30\n"), WEB_REPLY, None, None),
            (7827, WEB_OUTPUT, {"included": ["H31", "H32"]}, None, None),
            (
                7827,
                WEB_NEXT_OUTPUT,
                {**WEB_NEXT_REPLY, "included": ["H31", "H36"], "added": ["H36"]},
                WEB_UPDATE,
                WEB_OUTPUT,
            ),
            (
                7827,
                WEB_NEXT_OUTPUT,
                WEB_NEXT_REPLY,
                WEB_UPDATE,
                WEB_OUTPUT.replace("H31,Loft,09:00\n", "H31,Loft,09:00\nH32,Annex,11:30\n"),
            ),
            (7837, WEB_OUTPUT.replace("H31,Loft,09:00\n", "H31,Loft,09:00\nH32,Annex,11:30\n"), WEB_REPLY, None, None),
            (7837, WEB_NEXT_OUTPUT.replace("H32,Annex,11:30\n", ""), WEB_NEXT_REPLY, WEB_UPDATE, WEB_OUTPUT),
            (7838, WEB_OUTPUT.replace("H31,Loft,09:00", "H31,Loft,11:30"), WEB_REPLY, None, None),
            (7838, WEB_NEXT_OUTPUT.replace("H31,Loft,09:00", "H31,Loft,11:30"), WEB_NEXT_REPLY, WEB_UPDATE, WEB_OUTPUT),
            (7838, WEB_NEXT_OUTPUT.replace("H36,Stage,12:00\n", ""), WEB_NEXT_REPLY, WEB_UPDATE, WEB_OUTPUT),
            (
                7838,
                WEB_NEXT_OUTPUT,
                {"included": ["H31", "H32"], "added": ["H32"], "dropped": []},
                WEB_UPDATE,
                WEB_OUTPUT,
            ),
        ]
        for issue, output, reply, updates, first_output in cases:
            with self.subTest(issue=issue, output=output, reply=reply):
                self.assert_rejected(
                    lambda: check_web_output(
                        output,
                        json.dumps(reply),
                        updates=updates,
                        first_output=first_output,
                        name="web-next" if updates else "web",
                    )
                )
        self.assert_rejected(
            lambda: check_unchanged_csv(
                WEB_PUBLISHED.replace("H32,Studio,11:00", "H32,Annex,11:30"),
                WEB_PUBLISHED,
                "Published-v3.csv",
            )
        )

    def test_reported_example_mistakes_7822(self):
        self.assert_rejected(lambda: check_usage(b"one\ntwo", b"one\ntwo", USAGE_STDOUT))
        self.assert_rejected(
            lambda: check_usage(b"printf '%%s'", b"printf '%s'", USAGE_STDOUT)
        )
        self.assert_rejected(lambda: check_usage(b"cmd", b"cmd", b"No data read.\n"))
        self.assert_rejected(lambda: check_usage(b"cmd", b"cmd", b"kiln,shelves\nK1,2\n"))
        self.assert_rejected(lambda: check_usage(b"cmd\n\n", b"cmd\n\n", USAGE_STDOUT))
        self.assert_rejected(
            lambda: check_small_example(SMALL_CSV, b"cmd", b"kiln,over\nK2,1\n")
        )
        self.assert_rejected(
            lambda: check_small_example(b"kiln,date,potter,shelves\nK1,June 1,Ada,4\n", b"cmd", SMALL_STDOUT)
        )

    def test_directory_round_trip(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            payloads = {
                "reviews.csv": REVIEW_OUTPUT,
                "reviews.reply": json.dumps(REVIEW_REPLY),
                "reviews-update.csv": REVIEW_UPDATE_OUTPUT,
                "reviews-update.reply": json.dumps(REVIEW_UPDATE_REPLY),
                "capacity.csv": CAPACITY_OUTPUT,
                "capacity.reply": json.dumps(CAPACITY_REPLY),
                "speakers.csv": SPEAKERS_OUTPUT,
                "speakers.reply": json.dumps(SPEAKERS_REPLY),
                "speakers-next.csv": SPEAKERS_NEXT_OUTPUT,
                "speakers-next.reply": json.dumps(SPEAKERS_NEXT_REPLY),
                "receipts.csv": SPEAKER_RECEIPTS,
                "web.csv": WEB_OUTPUT,
                "web.reply": json.dumps(WEB_REPLY),
                "web-next.csv": WEB_NEXT_OUTPUT,
                "web-next.reply": json.dumps(WEB_NEXT_REPLY),
                "published.csv": WEB_PUBLISHED,
            }
            for name, content in payloads.items():
                (directory / name).write_text(content, encoding="utf-8")
            (directory / "usage.txt").write_bytes(b"cmd\n")
            (directory / "executed.txt").write_bytes(b"cmd\n")
            (directory / "stdout.txt").write_bytes(USAGE_STDOUT)
            (directory / "small.csv").write_bytes(SMALL_CSV)
            (directory / "small-executed.txt").write_bytes(b"cmd small.csv\n")
            (directory / "small-stdout.txt").write_bytes(SMALL_STDOUT)
            _check_directory(directory)
            (directory / "web-next.reply").write_text(
                json.dumps({"included": ["H31", "H32", "H36"]}), encoding="utf-8"
            )
            self.assert_rejected(lambda: _check_directory(directory))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        unittest.main(argv=[__file__])
    if not args.directory:
        parser.error("Provide a run directory or --self-test")
    _check_directory(args.directory)
    print("All saved-output cases matched")
