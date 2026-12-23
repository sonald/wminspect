#!/usr/bin/env python3
"""A dataset of questions that wminspect asked a decision service, with the right answers.

    cases.py add DATASET RECORDING...     take the questions out of recordings
    cases.py label DATASET                say what is right, one question after the other
    cases.py ask DATASET --url URL        put all questions to a service again
    cases.py report DATASET               how good the answers were
    cases.py train DATASET                requests with the right answers, for fine-tuning

A dataset has one question per line, in the words of the wire, and every answer it ever got.
The same question from another session is the same case. Recordings need their texts:

    wminspect -m ... --record FILE --record-keep title,project,local

`add` finds the right answers in the corrections made with `wminspect teach --session` and,
for made-up desktops, next to the recording. Cases of a real desktop hold window titles, so
they belong into a file of their own outside the repository; `ask` only sends them to services
on this machine."""

import argparse
import collections
import datetime
import hashlib
import json
import os
import subprocess
import sys
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'release'
UNCLEAR = 'insufficient_evidence'
# The end of the scale of a score and how far off an answer may be.
HIGHEST, TOLERANCE = 4, 1
MADE_UP = 'made-up'


def load(path):
    if not path.exists():
        return {}
    cases = (json.loads(line) for line in path.read_text().splitlines() if line)
    return {case['id']: case for case in cases}


def save(path, cases):
    part = path.with_name(path.name + '.part')
    with open(os.open(part, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'w') as file:
        for case in cases.values():
            file.write(json.dumps(case, ensure_ascii=False) + '\n')
    if path.exists():
        part.chmod(path.stat().st_mode & 0o777)
    part.replace(path)


def identity(state, question):
    text = json.dumps([state, question], ensure_ascii=False, sort_keys=True)
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def answered(case, model, said, confidence):
    """Keep an answer, unless the same model has said so before."""
    if isinstance(said, float):
        said = round(said, 2)
    confidence = None if confidence is None else round(confidence, 3)
    known = [answer for answer in case['answers'] if answer['model'] == model]
    if known and (known[-1]['said'], known[-1]['confidence']) == (said, confidence):
        return
    today = datetime.date.today().isoformat()
    case['answers'].append({'model': model, 'said': said, 'confidence': confidence, 'on': today})


# ---- where cases come from

def add(options):
    cases = load(options.dataset)
    before = len(cases)
    unlabelled = 0
    for recording in options.recordings:
        done = subprocess.run([options.wminspect, 'replay', recording, '--questions'],
                              capture_output=True, text=True)
        if done.returncode:
            sys.exit(f'{recording}: {done.stderr.strip()}')
        beside = recording.with_name(recording.stem + '.truth.json')
        truth = json.loads(beside.read_text()) if beside.exists() else {}
        for line in done.stdout.splitlines():
            found = json.loads(line)
            right = found['expected']
            by = 'user' if right is not None else None
            if right is None:
                answers = truth.get(found['decision'], {})
                rights = {json.dumps(answers.get(window)) for window in found['windows']}
                # Windows that look the same but are not: nobody could tell.
                right = json.loads(rights.pop()) if len(rights) == 1 else None
                by = 'script' if right is not None else None
            if right is None and not options.unlabelled:
                unlabelled += 1
                continue
            id = identity(found['state'], found['question'])
            case = cases.setdefault(id, {
                'id': id, 'source': options.source, 'decision': found['decision'],
                'state': found['state'], 'question': found['question'], 'expected': None,
                'by': None, 'answers': []})
            if right is not None and case['by'] != 'user':
                case.update(expected=right, by=by)
            answered(case, found['model'], found['said'], found['confidence'])
    save(options.dataset, cases)
    print(f'{len(cases) - before} new cases, {len(cases)} in all')
    if unlabelled:
        print(f'{unlabelled} questions without a right answer left out (--unlabelled takes them)')


def label(options):
    cases = load(options.dataset)
    todo = [case for case in cases.values() if case['expected'] is None
            and options.decision in (None, case['decision'])]
    for number, case in enumerate(todo, 1):
        print(f'\n[{number}/{len(todo)}] {case["decision"]}: {case["question"]["instructions"]}')
        for name, value in case['state'].items():
            print(f'  {name}: {json.dumps(value, ensure_ascii=False)}')
        for answer in case['answers']:
            print(f'  -- {answer["model"]} said {answer["said"]} ({answer["confidence"]})')
        criteria = case['question']['criteria']
        if case['question']['type'] == 'score':
            choices = list(range(len(criteria)))
            print('  ', ', '.join(f'{i} {word}' for i, word in enumerate(criteria)))
        else:
            choices = list(criteria)
            print('  ', ', '.join(f'{i} {word}' for i, word in enumerate(choices)))
        reply = input('number, Enter to skip, q to stop: ').strip()
        if reply == 'q':
            break
        if reply.isdigit() and int(reply) < len(choices):
            case.update(expected=choices[int(reply)], by='user')
            save(options.dataset, cases)


# ---- asking

def ask(options):
    cases = load(options.dataset)
    host = urllib.parse.urlsplit(options.url).hostname
    here = host in ('localhost', '127.0.0.1', '::1')
    if not here and any(case['source'] != MADE_UP for case in cases.values()):
        sys.exit(f'these are not all made up; they are not sent to {host}')
    headers = {'Content-Type': 'application/json'}
    if options.key_variable:
        headers['Authorization'] = 'Bearer ' + os.environ[options.key_variable]
    handlers = [urllib.request.ProxyHandler({})] if here else []
    opener = urllib.request.build_opener(*handlers)

    def put(case):
        body = {'model': options.model, 'state': case['state'],
                'questions': {'q0': case['question']}}
        request = urllib.request.Request(options.url, json.dumps(body).encode(), headers)
        try:
            with opener.open(request, timeout=options.timeout) as reply:
                return json.load(reply)
        except OSError as error:
            return error

    name = options.name or options.model
    asked = [case for case in cases.values() if not options.missing
             or all(answer['model'] != name for answer in case['answers'])]
    with ThreadPoolExecutor(options.workers) as pool:
        replies = list(pool.map(put, asked))
    for case, reply in zip(asked, replies):
        if isinstance(reply, OSError):
            print(f'{case["decision"]} {case["id"]}: no answer, {reply}')
            continue
        answer = reply['answers']['q0']
        said = answer['score'] if case['question']['type'] == 'score' else answer['choice']
        answered(case, options.name or reply.get('model', options.model), said,
                 answer['confidence'])
    save(options.dataset, cases)
    report(options)


# ---- judging

# From best to worst. "unsure" is an answer below the confidence wminspect asks for, which it
# does not use; "made up" is one where the state does not tell.
OUTCOMES = ['right', 'unsure', 'declined', 'made up', 'wrong']


def outcome(case, answer, confident):
    right, said = case['expected'], answer['said']
    if case['question']['type'] == 'score':
        return 'right' if abs(said - right) <= TOLERANCE else 'wrong'
    declined = said == UNCLEAR
    if right == UNCLEAR:
        return 'right' if declined or answer['confidence'] < confident else 'made up'
    if declined:
        return 'declined'
    if answer['confidence'] < confident:
        return 'unsure'
    return 'right' if said == right else 'wrong'


def judged(cases, confident):
    """The latest answer of every model to every question that has a right one."""
    for case in cases.values():
        latest = {answer['model']: answer for answer in case['answers']}
        for model, answer in latest.items():
            if case['expected'] is not None:
                yield case, answer, outcome(case, answer, confident)


def report(options):
    cases = load(options.dataset)
    tables = collections.defaultdict(collections.Counter)
    for case, answer, result in judged(cases, options.min_confidence):
        tables[case['decision'], answer['model']][result] += 1
    print(f'{"decision":<12} {"model":<30} {"cases":>5}'
          + ''.join(f' {name:>9}' for name in OUTCOMES))
    for (decision, model), counts in sorted(tables.items()):
        print(f'{decision:<12} {model:<30} {counts.total():>5}'
              + ''.join(f' {counts[name]:>9}' for name in OUTCOMES))
    scores = collections.defaultdict(list)
    for case, answer, _ in judged(cases, options.min_confidence):
        if case['question']['type'] == 'score':
            scores[case['decision'], answer['model']].append((case['expected'], answer['said']))
    for (decision, model), pairs in sorted(scores.items()):
        # A threshold can only work when what should score higher does.
        ordered = [b > a for right, a in pairs for more, b in pairs if more > right]
        if ordered:
            low = max(said for right, said in pairs if right <= TOLERANCE)
            high = min(said for right, said in pairs if right >= HIGHEST - TOLERANCE)
            print(f'{decision} by {model}: {sum(ordered)} of {len(ordered)} pairs in the right '
                  f'order; low ones up to {low / HIGHEST:.2f}, high ones from {high / HIGHEST:.2f}')
    unlabelled = sum(case['expected'] is None for case in cases.values())
    changed = sum(len({str(answer['said']) for answer in case['answers']
                       if answer['model'] == model}) > 1
                  for case in cases.values() if case['question']['type'] != 'score'
                  for model in {answer['model'] for answer in case['answers']})
    print(f'{len(cases)} cases, {unlabelled} without a right answer; '
          f'{changed} times a model has changed its answer')
    if getattr(options, 'failures', False):
        for case, answer, result in judged(cases, options.min_confidence):
            if result != 'right':
                shown = {name: value for name, value in case['state'].items()
                         if not isinstance(value, (dict, list))}
                print(f'{result}: {case["decision"]} {case["id"]} {answer["model"]} said '
                      f'{answer["said"]} ({answer["confidence"]}), not {case["expected"]}: '
                      f'{json.dumps(shown, ensure_ascii=False)[:options.width]}')


def train(options):
    cases = load(options.dataset)
    wanted = {case['id'] for case, answer, result in judged(cases, options.min_confidence)
              if result != 'right' and options.model in (None, answer['model'])}
    for case in cases.values():
        if case['expected'] is None or options.failures and case['id'] not in wanted:
            continue
        kind = case['question']['type']
        right = {'type': kind, 'score' if kind == 'score' else 'choice': case['expected']}
        print(json.dumps({'id': case['id'], 'state': case['state'],
                          'questions': {case['decision']: case['question']},
                          'answers': {case['decision']: right}}, ensure_ascii=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)

    def command(run, help):
        found = commands.add_parser(run.__name__, help=help)
        found.set_defaults(run=run)
        found.add_argument('dataset', type=Path)
        return found

    adding = command(add, 'take the questions out of recordings')
    adding.add_argument('recordings', type=Path, nargs='+')
    adding.add_argument('--source', default='desktop',
                        help=f'where they are from; {MADE_UP} ones may be sent anywhere')
    adding.add_argument('--unlabelled', action='store_true',
                        help='also questions whose right answer nobody has said yet')
    adding.add_argument('--wminspect', type=Path, default=TARGET / 'wminspect')
    labelling = command(label, 'say what is right')
    labelling.add_argument('--decision')
    asking = command(ask, 'put all questions to a service')
    asking.add_argument('--url', required=True)
    asking.add_argument('--model', default='default')
    asking.add_argument('--name', help='what to call the model in the dataset')
    asking.add_argument('--key-variable', metavar='NAME',
                        help='the environment variable that has the key')
    asking.add_argument('--timeout', type=float, default=60)
    asking.add_argument('--missing', action='store_true',
                        help='only questions this model has not answered yet')
    asking.add_argument('--workers', type=int, default=4, help='questions at a time')
    reporting = command(report, 'how good the answers were')
    reporting.add_argument('--failures', action='store_true', help='list them')
    reporting.add_argument('--width', type=int, default=160)
    training = command(train, 'write requests with the right answers')
    training.add_argument('--failures', action='store_true', help='only what went wrong')
    training.add_argument('--model', help='only what this model got wrong')
    for judging in (asking, reporting, training):
        judging.add_argument('--min-confidence', type=float, default=0.5,
                             help='as given to wminspect')
    options = parser.parse_args()
    options.run(options)


if __name__ == '__main__':
    main()
