"""Guarded whole-message and speculative phrase edits. Each capture owns its jobs."""

import re
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, wait
from http.client import HTTPException
from threading import Event
from time import perf_counter

from evals.reference import gemini, groq_editor
from evals.reference.cloud_keys import CloudError
from evals.reference.editing import (
    CORRECTION_CUE,
    clean,
    content_notes,
    numbered_list,
    numbers_changed,
    polish,
    resolve_meeting_times,
    review_notes,
)
from evals.reference.revisions import (
    between_values,
    local_revision_spans,
    only_literal_retraction,
    revision_spans,
)

STRUCTURE = re.compile(r"\b(?:во[- ]первых|во[- ]вторых|в[- ]третьих|в[- ]четв[её]ртых|"
                       r"first,|second,|third,|fourth,|новый абзац|new paragraph)", re.IGNORECASE)
_DIRECT_REQUEST = re.compile(r"\b(?:can|could|would|will) you\b", re.IGNORECASE)
_ASK_TO = re.compile(r"\b(?:(?:I|we) (?:want|need|would like) you to|please) ([a-z]+)\b", re.IGNORECASE)
_NEGATION = r"\b(?:не|нет|никогда|not|never|no)\b|n['’]t\b"
_POLAR_QUESTIONS = (
    (r"\b(?:whether|if)\b", r"\bwhether\s+or\s+not\b|\b(?:whether|if)\b[^.!?\n]*?\bor\s+not(?=\s*[.?!]?\s*$)"),
    (r"\bли\b", r"\bли\b[^.!?\n]*?\bили\s+нет(?=\s*[.?!]?\s*$)"),
)
_POLITENESS = re.compile(r"\b(?:please|пожалуйста)\b", re.IGNORECASE)
_SIGNALS = [
    (r"\b(?:all|every|each|все|всех|всем|всеми|кажд(?:ый|ая|ое|ую|ого|ой|ому|ом|ым))\b", "scope changed"),
    (groq_editor.UNCERTAINTY, "uncertainty changed"),
    (r"\b(?:I can help|я могу помочь)\b", "offer of help changed"),
    (r"\b(?:пока не|not yet)\b", "timing changed"),
    (r"\bNeeds Verification\b", "status changed"),
    (r"\bIntake\b", "intake reference changed"),
]


def _number_restart(context):
    return bool(CORRECTION_CUE.search(context) or re.search(_NEGATION, context, re.IGNORECASE))


def message_editor(draft):
    """Gemma handles ordinary prose in both languages. LFM3 recovers Russian restarts."""
    if re.search("[а-яё]", draft, re.IGNORECASE) and (
        CORRECTION_CUE.search(draft) or _number_restart(between_values(draft))
    ):
        return "lfm3"
    return "gemma"


def needs_edit(text):
    if STRUCTURE.search(text):
        return False
    if CORRECTION_CUE.search(text):
        return True
    return len(text.split()) >= 9


def _quotation_issue(source, result):
    # A valid pair of values can still be a misquotation. Allow different
    # quote marks but require the same quoted text, in order.
    def quotes(text):
        for match in re.finditer(r'“[^”]+”|«[^»]+»|"[^"]+"', text):
            yield match[0][1:-1]

    remaining = quotes(result)
    if any(span not in remaining for span in quotes(source)):
        return "quotation changed"
    return ""


def edit_issue(source, result, *, whole=False):
    """Return one short diagnostic. Keep dictated words out of notifications."""
    if not result:
        return "empty rewrite"
    # Resolve explicit time corrections before checking for lost negations.
    source = resolve_meeting_times(source)
    for note in review_notes(source, result):
        if note != "verify the intended correction":
            # Some review notes include the affected words after a colon.
            return note.partition(":")[0]
    return (whole and _quotation_issue(source, result)) or _message_issue(source, result, whole=whole)


def _negations(text, revisions=()):
    # A standalone negative between verified values can be a retraction.
    return [m for m in re.finditer(_NEGATION, text, re.IGNORECASE)
            if not (m[0].lower() in {"no", "нет", "не"}
                    and any(a <= m.start() < b for a, b in revisions))]


def _polarity(text, other, revisions=()):
    # Compare predicate negations separately from optional alternatives in
    # indirect questions. The question marker must survive in both versions.
    negatives = _negations(text, revisions)
    if negatives:
        for marker, alternative in _POLAR_QUESTIONS:
            if re.search(marker, other, re.IGNORECASE):
                ends = {m.end() for m in re.finditer(alternative, text, re.IGNORECASE)}
                negatives = [m for m in negatives if m.end() not in ends]
    return len(negatives)


def _retains_detail(source, after):
    """Allow substantial compression only with evidence from across the message."""
    kept = set(after)
    details = set()
    for part in re.split(r"[.!?\n]+", source.lower()):
        words = re.findall(r"\w+", part)
        # A repeated phrase elsewhere must not mask a lost sentence.
        if len(words) >= 2 and kept.isdisjoint(w for w in words if len(w) >= 4):
            return False
        details.update(w for w in words if len(w) >= 5)
    # Count distinct longer words so repetitions and short function words
    # don't dominate. The character floor in content_notes still applies.
    retained = len(details & kept)
    return retained >= 3 and 3 * retained >= 2 * len(details)


def _message_issue(source, result, *, whole, merged=False, revisions=(), grammar_reference=None):
    # Turning an indirect request into a direct question can change who
    # should find out the answer. Preserve the request on uncertain edits.
    if "?" not in source and "?" in result:
        for marker, _ in _POLAR_QUESTIONS:
            if re.search(marker, source, re.IGNORECASE) and not re.search(marker, result, re.IGNORECASE):
                return "request changed"
    if _POLITENESS.search(source) and not _POLITENESS.search(result):
        return "politeness lost"
    if _polarity(source, result, revisions) != _polarity(result, source):
        return "negation changed"
    for pattern, reason in _SIGNALS:
        if bool(re.search(pattern, source, re.IGNORECASE)) != bool(re.search(pattern, result, re.IGNORECASE)):
            return reason
    # "I want you to check" can become "Please check", never "I will check".
    for verb in _ASK_TO.findall(source):
        if not re.search(rf"(?:\b(?:you to|please|(?:can|could|would|will) you) |^|[.!?] ){verb}\b",
                         result, re.IGNORECASE):
            return "request changed"
    if whole:
        if _DIRECT_REQUEST.search(source) and not _DIRECT_REQUEST.search(result):
            return "request changed"
        if not merged and result.count("?") < source.count("?"):
            return "missing question"
        if result.count("\n") < source.count("\n"):
            return "line breaks lost"
    # A lone English -s change may alter how many things the speaker meant.
    # Keep the draft. The terminal comparison can still show the change.
    before = re.findall(r"\w+", (grammar_reference or source).lower())
    after = re.findall(r"\w+", result.lower())
    if len(before) == len(after):
        diff = [(a, b) for a, b in zip(before, after) if a != b]
        if len(diff) == 1:
            short, long = sorted(diff[0], key=len)
            if re.fullmatch(r"[a-z]{3,}", short) and long == short + "s":
                return "singular or plural changed"
    if (not merged and not revisions and len(result.split()) < len(source.split()) * 0.6
            and not _retains_detail(source, after)):
        return "too much removed"
    return ""


def safe_edit(source, result):
    return not edit_issue(source, result)


def _detail_words(text):
    words = CORRECTION_CUE.sub("", _DIRECT_REQUEST.sub("", text))
    return set(re.findall(r"[^\W\d_]{4,}", words.casefold()))


def check_groq_reply(source, candidate, changes=(), phonetic=()):
    """Validate the model's words against the transcript, without a local rewrite."""
    if not candidate:
        return source, "empty rewrite"
    revisions = revision_spans(source, candidate, changes)
    if revisions is None and not changes and "\n" in candidate:
        # Allow only mechanical numbering of a supported spoken list. Compare
        # each line separately, keeping all quantities and their positions.
        layout = numbered_list(source)
        if layout != source:
            def lines(text):
                return [line.strip().rstrip(".,;").casefold() for line in text.splitlines() if line.strip()]

            if lines(layout) == lines(candidate):
                revisions = []
    if revisions is None:
        return source, "numbers changed" if re.search(r"\d", source + candidate) else "unverified correction"
    reference = groq_editor.language_reference(source, phonetic)
    if reference is None:
        return source, "invalid language repair"
    reference = groq_editor.agreement_reference(reference, candidate)
    notes = content_notes(reference, candidate)
    if notes and only_literal_retraction(source, candidate, changes, revisions):
        # A retracted English name in bilingual speech can legitimately
        # disappear. Keep every other check, including quotations and roles.
        notes = [note for note in notes if not note.startswith("missing English words:")]
    if notes:
        return source, notes[0].partition(":")[0]
    merged = source.count("?") > candidate.count("?")
    if merged or revisions:
        # A merge may reduce the question count. Protect the content of
        # earlier questions and the details outside the reported revisions.
        before = _detail_words(reference)
        if revisions:
            left = min(a for a, _ in revisions)
            right = max(b for _, b in revisions)
            outside = _detail_words(source[:left]) | _detail_words(source[right:])
            before &= outside | _detail_words(source[:right].rpartition("?")[0])
        for old, _ in changes:
            if old.casefold() in source.casefold():
                before -= _detail_words(old)
        if not before.issubset(_detail_words(candidate)):
            return source, "missing details"
    issue = (_quotation_issue(source, candidate) or groq_editor.extra_issue(source, candidate)
             or _message_issue(source, candidate, whole=True, merged=merged,
                               revisions=revisions, grammar_reference=reference))
    return (source, issue) if issue else (candidate, "")


def _local_revision_issue(draft, candidate):
    """Keep the original guardrails unless a single revision is verifiable."""
    spans = local_revision_spans(draft, candidate)
    if spans is None:
        return "numbers changed"
    if not spans:
        return edit_issue(draft, candidate, whole=True)
    # A verified retraction can shorten a short message by more than half.
    notes = content_notes(draft, candidate, verified_revision=True)
    if notes:
        return notes[0].partition(":")[0]
    return _message_issue(draft, candidate, whole=True, revisions=spans)


class GroqReview:
    """Optional handoff of the desktop's one request to its own history entry."""

    def __init__(self, stopped):
        self.client = groq_editor.spare if groq_editor.client.lock.locked() else groq_editor.client
        self.deadline = stopped + groq_editor.REVIEW_BUDGET
        self.abort = Event()
        self.job = None

    def poll(self):
        if self.abort.is_set() or self.job.cancelled():
            return "", "Cancelled"
        if self.job.done():
            return _message_result(self.job, "")
        if perf_counter() >= self.deadline:
            self.abort.set()
            return "", "Groq timed out"
        return None


def _message_result(job, draft):
    try:
        return job.result()
    except CloudError as exc:
        return draft, str(exc)
    except (OSError, HTTPException, RuntimeError, KeyError, TypeError, ValueError):
        return draft, "Editor unavailable"


def _checked_message(draft, editor, abort, discard, deadline, review=None):
    finish_by = review.deadline if review else deadline

    def cancelled():
        return abort.is_set() or (discard is not None and discard.is_set()) or perf_counter() >= finish_by

    if editor == "groq":
        if review:
            reply = review.client.rewrite(draft, cancelled, deadline, reply_deadline=finish_by)
        else:
            reply = groq_editor.client.rewrite(draft, cancelled, deadline)
        if cancelled() or not reply:
            return draft, "Groq timed out"
        result, issue = check_groq_reply(draft, *groq_editor.parse_reply(reply))
        if cancelled():
            return draft, "Groq timed out"
        return (draft, f"Rewrite rejected · {issue}") if issue else (result, "")
    # Gemma tends to spell out digits. LFM3 already handles ordinary
    # dictation well with its native template, including word corrections.
    context = between_values(draft)
    cue = bool(CORRECTION_CUE.search(draft))
    speech_view = editor == "lfm3" and _number_restart(context)
    check_revision = speech_view or (editor == "lfm3" and cue) or (editor == "gemma" and bool(context or cue))
    attempts = ({},)
    if editor == "gemma":
        first = {"revision": True} if check_revision else {}
        attempts = (first, {**first, "copyedit": True})
    elif speech_view:
        # If the speech view loses details, retry with the punctuated draft.
        attempts = ({"revision": True}, {})
    for options in attempts:
        if cancelled():
            return draft, "Cancelled"
        if editor == "gemini":
            candidate = gemini.rewrite(draft, cancelled)
        else:
            candidate = polish(draft, editor, cancelled=abort, **options)
        if not isinstance(candidate, str) or not candidate.strip():
            return draft, "Editor unavailable"
        if check_revision:
            result = candidate
            issue = _local_revision_issue(draft, candidate)
        else:
            result = clean(candidate)
            issue = edit_issue(draft, candidate) or edit_issue(draft, result, whole=True)
        if not issue:
            return result, ""
    return draft, f"Rewrite rejected · {issue}"


def polish_message(draft, editor=None, *, discard=None, timeout=20, stopped=None, review=None):
    """Keep both attempts within one deadline. Fall back to the input draft."""
    if discard and discard.is_set():
        return draft, "Cancelled"
    deadline = perf_counter() + timeout
    if editor == "groq":
        stop = perf_counter() if stopped is None else stopped
        if review:
            review.deadline = min(deadline, review.deadline)
        deadline = min(deadline, stop + groq_editor.STOP_BUDGET)
    elif review:
        raise ValueError("Late review requires the Groq editor")
    if deadline <= perf_counter():
        return draft, "Polish timed out"
    # Bound input to leave room for the reply in the local 4K context.
    if len(draft) > 3500:
        return draft, "Long message"
    abort = review.abort if review else Event()
    pool = ThreadPoolExecutor(max_workers=1)
    try:
        job = pool.submit(_checked_message, draft, editor or message_editor(draft), abort, discard, deadline, review)
        # A cold Ollama runner can block before the first streamed token.
        while not job.done():
            if discard and discard.is_set():
                return draft, "Cancelled"
            remaining = deadline - perf_counter()
            if remaining <= 0:
                break
            wait([job], timeout=min(remaining, 0.05))
        if discard and discard.is_set():
            return draft, "Cancelled"
        if perf_counter() >= deadline:
            if review and review.deadline > deadline:
                review.job = job
            return draft, "Polish timed out"
        return _message_result(job, draft)
    finally:
        if not review or review.job is None:
            abort.set()
        pool.shutdown(wait=False, cancel_futures=True)


def polish_with_gemini(draft, *, discard=None, timeout=20):
    """Try one cloud edit, then local Polished on the same draft within the remaining time."""
    deadline = perf_counter() + timeout
    result, issue = polish_message(draft, "gemini", discard=discard, timeout=min(timeout, gemini.TIMEOUT))
    if not issue or issue in ("Cancelled", "Long message"):
        return result, issue, ""
    if issue == "Polish timed out":
        issue = "Gemini timed out"
    elif issue.startswith("Rewrite rejected"):
        issue = issue.replace("Rewrite rejected", "Gemini rejected", 1)
    result, local_issue = polish_message(draft, discard=discard, timeout=deadline - perf_counter())
    return result, local_issue, issue


def polish_note(issue, cloud_issue=""):
    if issue:
        reason = issue.removeprefix("Rewrite rejected · ")
        return " · ".join(filter(None, ("Kept draft", cloud_issue, reason)))
    return f"Local polish · {cloud_issue}" if cloud_issue else ""


class SmartEditor:
    """Only the sequential ASR worker adds text. finish runs after ASR drains."""

    def __init__(self, editor):
        self.editor = editor
        self.pool = ThreadPoolExecutor(max_workers=1)
        self.cancelled = Event()
        self.stopped = Event()
        self.blocks = []
        self.pending = ""
        self.error = None
        self.offline = False
        self.cache = {}

    def _edit(self, text):
        if self.cancelled.is_set() or self.offline:
            return ""
        try:
            # Only the single editor thread accesses this cache, scoped to one take.
            if text not in self.cache:
                self.cache[text] = polish(text, self.editor, cancelled=self.cancelled)
            return self.cache[text]
        except (OSError, HTTPException, RuntimeError, KeyError, ValueError) as exc:
            self.error = str(exc)
            # A slow first response during model startup need not disable the
            # remaining phrases. Avoid retrying a server that is offline.
            self.offline = not isinstance(exc, TimeoutError)
            return ""

    def add(self, text, final=False):
        if self.cancelled.is_set():
            return
        if self.blocks and (CORRECTION_CUE.search(text[:50]) or
                            re.search(r"\b(?:actually|instead|точнее|хотя нет)[.!?]$", self.blocks[-1][0], re.IGNORECASE)):
            # A correction can retract a proposal from the previous segment.
            # Reconsider the complete thought, even if an earlier draft finished.
            previous, obsolete = self.blocks.pop()
            if obsolete:
                obsolete.cancel()
            self.pending = (previous + " " + self.pending).strip()
        self.pending = (self.pending + " " + text).strip()
        if final or self.stopped.is_set() or not text.endswith((".", "!", "?")):
            return
        source = self.pending
        # A pause can put a full stop in the middle of a sentence. Give short
        # fragments the next segment as context instead of skipping each one.
        eligible = needs_edit(source)
        if not eligible and not STRUCTURE.search(source):
            return
        self.pending = ""
        job = None
        if eligible and not self.offline and len(source) < 1200:
            job = self.pool.submit(self._edit, clean(source) or source)
        self.blocks.append((source, job))

    def finish(self, original, deadline):
        jobs = [job for _, job in self.blocks if job]
        done, _ = wait(jobs, timeout=max(0, deadline - perf_counter()))
        self.cancelled.set()
        parts = []
        counts = Counter()
        for source, job in self.blocks:
            if job and job not in done:
                counts["late"] += 1
            elif job and not job.cancelled():
                candidate = job.result()
                baseline = clean(source) or source
                if not candidate:
                    counts["failed"] += 1
                elif candidate == baseline:
                    counts["unchanged"] += 1
                elif safe_edit(baseline, candidate):
                    parts.append(candidate)
                    counts["changed"] += 1
                    continue
                else:
                    counts["rejected"] += 1
            parts.append(source)
        if self.pending:
            parts.append(self.pending)
        draft = clean(original)
        result = clean(" ".join(parts)) if counts["changed"] else draft
        if counts["changed"] and (result == draft or numbers_changed(original, result)):
            counts["unchanged" if result == draft else "rejected"] += counts.pop("changed")
            result = draft
        status = "fast cleanup only"
        if jobs:
            status = f"{counts['changed']}/{len(jobs)} background edits changed text"
            for kind in ("unchanged", "rejected", "late", "failed"):
                if counts[kind]:
                    status += f", {counts[kind]} {kind}"
        if self.error:
            status += f"  |  editor error ({self.error})"
        return result or original, status

    def close(self):
        self.cancelled.set()
        self.pool.shutdown(wait=False, cancel_futures=True)
