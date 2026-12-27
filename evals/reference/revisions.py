"""Check self-corrections against the transcript without generating message text."""

import re

from evals.reference.editing import CORRECTION_CUE

# A declaration can explain why a number vanished. It cannot authorize a
# number that wasn't spoken, a different order or a change of time of day.
_NUMBER = re.compile(r"(\d+(?:[.,:]\d+)*)(?:[ \t]*([ap])\.?m\b\.?)?", re.IGNORECASE)
_VALUE_CUE = re.compile(rf"{CORRECTION_CUE.pattern}|\bmake that\b", re.IGNORECASE)


def _values(text):
    return _NUMBER.findall(text.lower())


def _literal_revision(source, result, old, new):
    """Both values must have been spoken in order. Only the replacement can remain."""
    earlier = re.compile(rf"(?<!\w){re.escape(old)}(?!\w)", re.IGNORECASE)
    later = re.compile(rf"(?<!\w){re.escape(new)}(?!\w)", re.IGNORECASE)
    left = earlier.search(source)
    if not left or earlier.search(result) or not later.search(result):
        return None
    right = later.search(source, left.end())
    return (left.end(), right.start()) if right else None


def revision_spans(source, result, changes):
    """Check declared replacements against the source. Never construct the output text."""
    matches = list(_NUMBER.finditer(source.lower()))
    values = [m.groups("") for m in matches]
    expected = []
    spans = []
    start = 0
    for old, new in changes:
        before, after = _values(old), _values(new)
        if not before and not after:
            span = _literal_revision(source, result, old, new)
            if not span:
                return None
            spans.append(span)
            continue
        if len(before) != 1 or len(after) != 1:
            return None
        for i in range(start, len(values) - 1):
            if (values[i][0], values[i + 1][0]) == (before[0][0], after[0][0]):
                break
        else:
            return None
        expected.extend(values[start:i])
        expected.append((values[i + 1][0], values[i + 1][1] or values[i][1]))
        spans.append((matches[i].end(), matches[i + 1].start()))
        start = i + 2
    expected.extend(values[start:])
    for left, right in spans:
        gap = source[left:right]
        if not gap.strip() or re.search(r"\b(?:or|или|либо)\b", gap, re.IGNORECASE):
            return None
    return spans if expected == _values(result) else None


def _tokens(text):
    return re.findall(r"\w+|[^\w\s.,!?…]", text.casefold())


def between_values(text):
    """Return the context between the outermost numbers, if there are two."""
    numbers = list(_NUMBER.finditer(text))
    return text[numbers[0].end():numbers[-1].start()] if len(numbers) > 1 else ""


def _word_revision(source, result):
    """Check a single retracted word. The rest of the message must match."""
    edited = _tokens(result)
    for cue in CORRECTION_CUE.finditer(source):
        before, after = _tokens(source[:cue.start()]), _tokens(source[cue.end():])
        if before and before[-1] == "no":
            before.pop()
        if not before or not after or not before[-1].isalpha() or not after[0].isalpha():
            continue
        if edited[:len(before) - 1] != before[:-1] or edited[len(before) - 1:] != after:
            continue
        spans = revision_spans(source, result, [(before[-1], after[0])])
        if spans and spans[0][0] <= cue.start() and spans[0][1] >= cue.end():
            return spans
    return []


def _gap_supported(gap, before, kept):
    """A contrast alone is insufficient. Require a retraction or a restart
    with a repeated content word. Do not excuse unrelated deletions.
    """
    rest, cue_count = _VALUE_CUE.subn(" ", gap)
    words = _tokens(rest)
    negatives = [word for word in words if word in {"no", "нет", "не"}]
    if len(negatives) > 1:
        return False
    if not cue_count and not negatives:
        return False
    if "не" in negatives:
        repeated = set(before).intersection(words[words.index("не") + 1:])
        if not any(len(word) >= 4 for word in repeated):
            return False
    # Keep units and other intervening details in their original order.
    stream = iter(words)
    if not all(word in stream for word in kept):
        return False
    omitted = set(words) - set(kept) - set(before)
    return omitted <= {"no", "нет", "не", "а"}


def only_literal_retraction(source, result, changes, spans):
    """Verify one declared word or phrase changed and every surrounding token survived."""
    if len(spans) != 1 or len(changes) != 1:
        return False
    old, new = changes[0]
    if not all(value.strip() and all(word.isalpha() for word in value.split()) for value in (old, new)):
        return False
    # revision_spans already located both literal values in order. Only
    # excuse the retracted phrase when the intervening speech supports it.
    left, right = spans[0]
    before = _tokens(source[:left - len(old)])
    after = _tokens(source[right:])
    edited = _tokens(result)
    gap = source[left:right]
    return (edited[:len(before)] == before and edited[len(before):] == after
            and _gap_supported(gap, before[-1:], []))


def local_revision_spans(source, result):
    """Check plain-text replies. Return [] for ordinary edits and None for
    unsupported number changes. Only the model can supply the edited text.
    """
    if _values(source) == _values(result):
        return _word_revision(source, result) if source != result else []

    # Find the first difference in the model's answer. It must be exactly
    # one earlier value disappearing in favour of the following spoken value.
    original = list(_NUMBER.finditer(source))
    edited = list(_NUMBER.finditer(result))
    if len(original) != len(edited) + 1:
        return None
    for i, current in enumerate(edited):
        if original[i][1] != current[1]:
            break
    else:
        return None
    old, new = original[i:i + 2]
    spans = revision_spans(source, result, [(old[0], new[0])])
    if spans != [(old.end(), new.start())]:
        return None

    # Check the words outside the edit independently. Preserve even short
    # units, names, negations and other numbers in their original positions.
    before = _tokens(source[:old.start()])
    tail = _tokens(source[new.end():])
    gap = source[old.end():new.start()]
    # The recognizer sometimes encloses just the restart in double quotes.
    # Do not edit inside quoted speech or consume a quote from another clause.
    prefix = source[:old.start()]
    if (prefix.count('"') % 2 or prefix.count("«") != prefix.count("»")
            or prefix.count("“") != prefix.count("”")):
        return None
    if gap.count('"') == 1 and tail[:1] == ['"']:
        gap = gap.replace('"', "")
        tail = tail[1:]
    if _tokens(result[:current.start()]) != before:
        return None
    remaining = _tokens(result[current.end():])
    if tail and remaining[-len(tail):] != tail:
        return None
    kept = remaining[:len(remaining) - len(tail)]

    return spans if _gap_supported(gap, before, kept) else None
