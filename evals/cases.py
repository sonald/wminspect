#!/usr/bin/env python3
"""A dataset of questions that wminspect asked a decision service, with the right answers.

    cases.py add DATASET RECORDING...     take the questions out of recordings
    cases.py label DATASET                say what is right, one question after the other
    cases.py ask DATASET --url URL --model NAME     put the questions to a service again
    cases.py report DATASET               how good the answers were
    cases.py profile DATASET... --out FILE          what the numbers of each model mean
    cases.py train DATASET                requests with the right answers, for fine-tuning

A dataset has one question per line, in the words of the wire, and every answer it ever got.
The same question from another session is the same case. Recordings need their texts:

    wminspect -m ... --record FILE --record-keep title,project,local

`add` finds the right answers in the corrections made with `wminspect teach --session` and,
for made-up desktops, next to the recording. Cases of a real desktop hold window titles, so
they belong into a file of their own outside the repository; `ask` only sends them to services
on this machine.

No model is the standard here. The numbers of two models do not mean the same, and those of one
model change when it is trained again, so scores are judged by their order, and `profile` works
out for each model what its numbers mean and how sure it has to be before it may hide a window.
wminspect reads that from ~/.local/share/wminspect/models.json."""

import argparse
import collections
import datetime
import hashlib
import itertools
import json
import math
import operator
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
# The end of the scale of a score.
HIGHEST = 4
# With fewer answers nothing is said about a model.
ENOUGH = 10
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
    itself = {reply.get('model', name) for reply in replies if isinstance(reply, dict)}
    if itself - {options.model}:
        print(f'the service calls itself {", ".join(sorted(itself))}; wminspect looks for what is '
              'known about a model under that name')
    for case, reply in zip(asked, replies):
        if isinstance(reply, OSError):
            print(f'{case["decision"]} {case["id"]}: no answer, {reply}')
            continue
        answer = reply['answers']['q0']
        said = answer['score'] if case['question']['type'] == 'score' else answer['choice']
        answered(case, name, said, answer['confidence'])
    save(options.dataset, cases)
    report(options)


# ---- judging

# From best to worst. "unsure" is an answer below the confidence wminspect asks for, which it
# does not use; "made up" is one where the state does not tell.
OUTCOMES = ['right', 'unsure', 'declined', 'made up', 'wrong']


def outcome(case, answer, confident, others):
    """`others`: right answers to the same question about other windows, and what was said."""
    right, said = case['expected'], answer['said']
    if case['question']['type'] == 'score':
        # What a score is worth shows in its order, not in the number.
        return 'right' if all((said < score) == (right < more) and said != score
                              for more, score in others if more != right) else 'wrong'
    declined = said == UNCLEAR
    if right == UNCLEAR:
        return 'right' if declined or answer['confidence'] < confident else 'made up'
    if declined:
        return 'declined'
    if answer['confidence'] < confident:
        return 'unsure'
    return 'right' if said == right else 'wrong'


def wording(case):
    """The question itself, whatever window it is about: kind, text, options and inputs."""
    question = case['question']
    options = () if question['type'] == 'score' else \
        tuple(sorted(set(question['criteria']) - {UNCLEAR}))
    return question['type'], question['instructions'], options, tuple(sorted(case['state']))


def latest(cases):
    """The last answer of every model to every question that has a right one."""
    for case in cases.values():
        if case['expected'] is not None:
            for answer in {answer['model']: answer for answer in case['answers']}.values():
                yield case, answer


def judged(cases, confident):
    scores = collections.defaultdict(list)
    for case, answer in latest(cases):
        if case['question']['type'] == 'score':
            scores[wording(case), answer['model']].append((case['expected'], answer['said']))
    for case, answer in latest(cases):
        others = scores[wording(case), answer['model']]
        yield case, answer, outcome(case, answer, confident, others)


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


# ---- what the numbers of a model mean

def rising(points):
    """The rising steps closest to the points: (from, to, height)."""
    steps = []
    for number, values in sorted(points.items()):
        steps.append([number, number, sum(values), len(values)])
        while len(steps) > 1 and steps[-2][2] * steps[-1][3] >= steps[-1][2] * steps[-2][3]:
            _, end, total, count = steps.pop()
            steps[-1][1:] = [end, steps[-1][2] + total, steps[-1][3] + count]
    return [(start, end, total / count) for start, end, total, count in steps]


def is_shown(right, wrong, options):
    """Whether so many mistakes would be a rare piece of luck for a model that makes more than
    it may."""
    count = right + wrong
    luck = sum(math.comb(count, k) * options.wrong ** k * (1 - options.wrong) ** (count - k)
               for k in range(wrong + 1))
    return luck <= 1 - options.certainty


def least(right, count, certainty):
    """The smallest share of right answers that would not make so many of them a rare piece of
    luck."""
    low, high = 0.0, 1.0
    for _ in range(30):
        share = (low + high) / 2
        luck = sum(math.comb(count, k) * share ** k * (1 - share) ** (count - k)
                   for k in range(right, count + 1))
        low, high = (share, high) if luck <= 1 - certainty else (low, share)
    return low


def shares(points, certainty):
    """Between which limits the share of right answers lies, by confidence. wminspect corrects
    the word of a model only where it is outside, so a few answers do not change it."""
    found = []
    for start, end, height in rising(points):
        count = sum(len(values) for sure, values in points.items() if start <= sure <= end)
        right = round(height * count)
        found.append({'from': start, 'to': end, 'least': least(right, count, certainty),
                      'most': 1 - least(count - right, count, certainty)})
    # What holds for an answer holds for a surer one, and the other way round.
    for before, step in zip(found, found[1:]):
        step['least'] = max(step['least'], before['least'])
    for step, after in reversed(list(zip(found, found[1:]))):
        step['most'] = min(step['most'], after['most'])
    return [{name: round(value, 3) for name, value in step.items()} for step in found]


def profile(options):
    cases = {}
    for dataset in options.datasets:
        for id, case in load(dataset).items():
            known = cases.setdefault(id, case)
            if known is not case:
                known['answers'] = known['answers'] + case['answers']
    answers = collections.defaultdict(list)
    for case, answer in latest(cases):
        answers[answer['model'], wording(case)].append((case['expected'], answer))
    names = {wording(case): case['decision'] for case in cases.values()}
    models = {}
    for (model, words), given in sorted(answers.items()):
        kind, text, choices, inputs = words
        # Declining is always allowed and never counts.
        given = [(right, answer['said'], answer['confidence']) for right, answer in given
                 if answer['said'] != UNCLEAR]
        points, record, note = collections.defaultdict(list), {}, ''
        if kind == 'score':
            pairs = [said < more for right, said, _ in given for higher, more, _ in given
                     if right < higher]
            low, high = (sum(side(right, HIGHEST / 2) for right, _, _ in given)
                         for side in (operator.lt, operator.gt))
            for right, said, _ in given:
                points[round(said / HIGHEST, 4)].append(right / HIGHEST)
            usable = min(low, high) >= 3 and sum(pairs) >= 0.9 * len(pairs)
            note = f'{sum(pairs)} of {len(pairs)} pairs in the right order'
        else:
            usable = True
            for right, said, sure in given:
                points[sure].append(said == right)
            # From the surest answer down. Mistakes far below do not speak against the top.
            hides, missing = None, []
            for level in sorted(points, reverse=True):
                results = [ok for sure, oks in points.items() if sure >= level for ok in oks]
                right, wrong = sum(results), len(results) - sum(results)
                if is_shown(right, wrong, options):
                    hides = level
                missing.append(next(more for more in itertools.count()
                                    if is_shown(right + more, wrong, options)))
            if hides is not None:
                record['hides_from'] = hides
                note = f'may hide windows from {hides:.2f} on'
            else:
                note = f'may not hide windows; {min(missing, default="?")} more right answers needed'
        if len(given) < ENOUGH:
            usable, note = False, f'fewer than {ENOUGH} answers, nothing said'
            record = {}
        if usable and kind != 'score':
            record['shares'] = shares(points, options.certainty)
        elif usable:
            scale = []
            for start, end, height in rising(points):
                scale += [[start, round(height, 3)]] + [[end, round(height, 3)]] * (end > start)
            record['scale'] = scale
        print(f'{names[words]:<12} {model:<30} {len(given):>4} answers: {note}')
        if record:
            ask = 'score' if kind == 'score' else 'decide' if choices == ('no', 'yes') else 'choose'
            options_given = {'options': choices} if ask == 'choose' else {}
            models.setdefault(model, []).append({
                'ask': ask, 'question': text, **options_given, 'inputs': inputs,
                'cases': len(given), **record})
    if options.out:
        text = json.dumps({'models': models}, ensure_ascii=False, indent=1)
        options.out.parent.mkdir(parents=True, exist_ok=True)
        options.out.write_text(text + '\n')
        print(f'written to {options.out}')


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
    asking.add_argument('--model', required=True, help='what the service calls it')
    asking.add_argument('--name', help='what to call it in the dataset, if not the same')
    asking.add_argument('--key-variable', metavar='NAME',
                        help='the environment variable that has the key')
    asking.add_argument('--timeout', type=float, default=60)
    asking.add_argument('--missing', action='store_true',
                        help='only questions this model has not answered yet')
    asking.add_argument('--workers', type=int, default=4, help='questions at a time')
    reporting = command(report, 'how good the answers were')
    reporting.add_argument('--failures', action='store_true', help='list them')
    reporting.add_argument('--width', type=int, default=160)
    profiling = commands.add_parser('profile', help='what the numbers of each model mean')
    profiling.set_defaults(run=profile)
    profiling.add_argument('datasets', type=Path, nargs='+')
    profiling.add_argument('--out', type=Path, help='for wminspect; an old one is replaced')
    profiling.add_argument('--wrong', type=float, default=0.1,
                           help='the share of wrong answers a model may give and still hide')
    profiling.add_argument('--certainty', type=float, default=0.9,
                           help='how sure the cases have to make us of what they show')
    training = command(train, 'write requests with the right answers')
    training.add_argument('--failures', action='store_true', help='only what went wrong')
    training.add_argument('--model', help='only what this model got wrong')
    for judging in (asking, reporting, training):
        judging.add_argument('--min-confidence', type=float, default=0.5,
                             help='below it an answer is unsure, by the own word of the model')
    options = parser.parse_args()
    options.run(options)


if __name__ == '__main__':
    main()
