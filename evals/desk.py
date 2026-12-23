#!/usr/bin/env python3
"""Put the questions of the built-in sheets about a made-up desktop and record the answers.

    cargo build --release --examples --bins
    python3 evals/desk.py DIR --provider local --provider-url http://127.0.0.1:8094/v1/systemone
    python3 evals/cases.py add evals/made-up.jsonl DIR/*.jsonl --source made-up

Everything happens on X servers of its own (needs Xvfb, openbox and xdotool). What is not said
here goes to wminspect as it is. Next to every recording the right answers are written."""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

import windows as made_up

ROOT = Path(__file__).resolve().parent.parent
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'release'
QUIET = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def private_server(size):
    """An X server of its own, and its display."""
    read, write = os.pipe()
    server = subprocess.Popen(
        ['Xvfb', '-displayfd', str(write), '-screen', '0', size + 'x24', '-nolisten', 'tcp'],
        pass_fds=[write], start_new_session=True, **QUIET)
    os.close(write)
    display = os.fdopen(read).readline().strip()
    if not display:
        sys.exit('Xvfb does not start')
    return server, ':' + display


class Desk:
    """A private X server with a window manager and a client that opens what it is told."""

    def __init__(self, env=None):
        self.server, display = private_server('1600x1000')
        self.env = {**os.environ, **(env or {}), 'DISPLAY': display}
        self.manager = subprocess.Popen(['openbox'], env=self.env, **QUIET)
        time.sleep(1)
        self.stage = subprocess.Popen([TARGET / 'examples/stage'], env=self.env, text=True,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.ids = {}

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.stage.stdin.close()
        for process in (self.stage, self.manager, self.server):
            process.terminate()
            process.wait()

    def do(self, *orders):
        for order in (*orders, {'op': 'sleep', 'ms': 200}, {'op': 'ready'}):
            self.stage.stdin.write(json.dumps(order) + '\n')
        self.stage.stdin.flush()
        for line in self.stage.stdout:
            if line.strip() == 'ready':
                return
            opened = json.loads(line)
            self.ids[opened['name']] = opened['id']
        sys.exit('the stage client gave up')

    def click(self, x, y):
        subprocess.run(['xdotool', 'mousemove', str(x), str(y), 'click', '1'], env=self.env,
                       check=True)
        time.sleep(0.3)


def opened(name, title='', **more):
    return {'op': 'open', 'name': name, 'title': title, **more}


def editor(name='editor', title='tide.rs — tidepool', **more):
    return opened(name, title, type='NORMAL', cls=['mousepad', 'Mousepad'], **more)


def of(name, **more):
    return lambda op: {'op': op, 'name': name, **more}


def nap(ms):
    return {'op': 'sleep', 'ms': ms}


def brief(name, title, ms, **more):
    return [opened(name, title, **more), nap(ms), of(name)('close')]


def flapping(name, sizes, times=16, ms=20):
    steps = ([of(name, to=sizes[i % len(sizes)])('resize'), nap(ms)] for i in range(times))
    return [order for step in steps for order in step]


BROWSER = dict(type='NORMAL', cls=['firefox', 'Firefox'])
# Sheet, what is there before, what happens, and the right answers: decision, window, answer.
# A step that is a pair of numbers is a click there, after everything else.
SCENES = {
    'click': ('focus-changes', [editor(at=[0, 0], size=[600, 500]),
                                opened('web', 'Tide tables', at=[800, 0], size=[600, 500], **BROWSER)],
              [(300, 250)], [('why', 'editor', 'user_switch')]),
    'dialog': ('focus-changes', [editor()],
               [opened('ask', 'Save changes to tide.rs?', type='DIALOG', parent='editor',
                       cls=['mousepad', 'Mousepad'], size=[420, 160])],
               [('why', 'ask', 'dialog')]),
    'closed': ('focus-changes', [editor(), opened('web', 'Tide tables', **BROWSER)],
               [of('web')('close')], [('why', 'editor', 'closed')]),
    'stolen': ('focus-changes', [editor()],
               [opened('upd', 'Software updates are available', type='NORMAL',
                       cls=['updater', 'Updater']), of('upd')('activate')],
               [('why', 'upd', 'suspected_focus_steal')]),
    'raised': ('focus-changes', [opened('chat', 'General chat', type='NORMAL',
                                        cls=['chatter', 'Chatter']), editor()],
               [of('chat')('activate')], [('why', 'chat', 'suspected_focus_steal')]),
    'error': ('brief-windows', [editor()],
              brief('err', 'Error: could not write tide.db (disk full)', 120, type='DIALOG',
                    parent='editor', cls=['mousepad', 'Mousepad'], size=[420, 160]),
              [('kind', 'err', 'error_dialog')]),
    'crash': ('brief-windows', [editor()],
              brief('err', 'tided: segmentation fault', 90, cls=['xmessage', 'Xmessage'],
                    size=[380, 120]), [('kind', 'err', 'error_dialog')]),
    'hint': ('brief-windows', [editor()],
             brief('tip', '', 150, bare=True, type='TOOLTIP', parent='editor',
                   cls=['mousepad', 'Mousepad'], size=[160, 26]), [('kind', 'tip', 'tooltip')]),
    'plain-hint': ('brief-windows', [editor()],
                   brief('tip', 'tooltip', 150, bare=True, cls=['xfig', 'Fig'], size=[160, 26]),
                   [('kind', 'tip', 'tooltip')]),
    'menu': ('brief-windows', [editor()],
             brief('pop', '', 200, bare=True, type='POPUP_MENU', cls=['firefox', 'Firefox'],
                   size=[260, 400]), [('kind', 'pop', 'menu')]),
    'plain-menu': ('brief-windows', [editor()],
                   brief('pop', '', 200, bare=True, cls=['xterm', 'XTerm'], size=[180, 260]),
                   [('kind', 'pop', 'menu')]),
    'message': ('brief-windows', [editor()],
                brief('msg', 'Low battery', 200, type='NOTIFICATION', cls=['notifyd', 'Notifyd'],
                      size=[320, 130]), [('kind', 'msg', 'notification')]),
    'splash': ('brief-windows', [editor()],
               brief('spl', 'splash', 200, type='SPLASH', cls=['loader', 'Loader'],
                     size=[480, 300]), [('kind', 'spl', 'other')]),
    'update': ('brief-windows', [editor()],
               brief('upd', 'Software updates are available', 100, type='NORMAL',
                     cls=['updater', 'Updater']), [('kind', 'upd', 'other')]),
    'two-sizes': ('resize-loops', [editor()], flapping('editor', [[700, 500], [724, 500]]),
                  [('cause', 'editor', 'suspected_layout_conflict')]),
    'scrollbar': ('resize-loops', [opened('web', 'Tide tables', **BROWSER)],
                  flapping('web', [[1000, 700], [985, 700], [1000, 700], [1000, 685]]),
                  [('cause', 'web', 'suspected_layout_conflict')]),
}


def play(desk, steps):
    desk.do(*(step for step in steps if isinstance(step, dict)))
    for step in steps:
        if isinstance(step, tuple):
            desk.click(*step)


# No built-in sheet asks for a score. Questions like this one are here to see what the scores of
# a model are worth.
DISTRACTION = """
decision distraction: Score requires context.project =
    score("估计该窗口打断当前任务的程度",
        inputs=[purpose, window.title, context.project.goal]);
"""


def about_windows(sheets):
    """One sheet for each decision, so that no rule keeps a window from being asked about."""
    text = (sheets / 'project-windows.rule').read_text()
    start, last = text.index('enum Role'), text.index('decision related')
    head = f'version 2;\n{text[start:text.index("}\n", last) + 2]}{DISTRACTION}'
    wanted = {'role': 'role=application', 'purpose': 'purpose=other', 'related': 'related=true',
              'distraction': 'all(role=application, distraction>0.9)'}
    return {name: f'{head}{condition}: highlight;\n' for name, condition in wanted.items()}


class Recorder:
    def __init__(self, directory, wminspect, options):
        self.directory, self.wminspect, self.options = directory, wminspect, options

    def command(self, name, *arguments):
        path = self.directory / f'{name}.jsonl'
        return [self.wminspect, *arguments, '--record', path,
                '--record-keep', 'title,project,local', *self.options]

    def truth(self, name, answers):
        """`answers`: decision, id of the window, right answer."""
        found = {}
        for decision, window, answer in answers:
            found.setdefault(decision, {})[window] = answer
        path = self.directory / f'{name}.truth.json'
        path.write_text(json.dumps(found, indent=1))

    def list(self, desk, name, *arguments):
        """Look once, and wait for all answers."""
        done = subprocess.run(self.command(name, *arguments), env=desk.env, text=True,
                              capture_output=True, timeout=600)
        print(f'{name}: {(done.stderr.strip().splitlines() or ["?"])[-1]}')

    def watch(self, desk, name, patience, happen, *arguments):
        """Monitor while something happens, and wait a little for the last answers."""
        out, log = (open(self.directory / f'{name}.{kind}', 'w+') for kind in ('out', 'err'))
        watcher = subprocess.Popen(self.command(name, '-m', *arguments), env=desk.env,
                                   stdout=out, stderr=log)
        began = time.monotonic()
        time.sleep(1.5)
        happen()
        time.sleep(patience)
        watcher.send_signal(signal.SIGINT)
        _, status, used = os.wait4(watcher.pid, 0)
        log.seek(0)
        print(f'{name}: {(log.read().strip().splitlines() or ["?"])[-1]}')
        if status:
            print(f'{name}: ended with {status}')
        print(f'{name}: {used.ru_utime + used.ru_stime:.2f} s of CPU time in '
              f'{time.monotonic() - began:.0f} s, {used.ru_maxrss / 1024:.0f} MB')


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('directory', type=Path, help='a new directory for the recordings')
    parser.add_argument('--sheets', type=Path, default=ROOT / 'sheets')
    parser.add_argument('--wminspect', type=Path, default=TARGET / 'wminspect')
    parser.add_argument('--patience', type=float, default=1.5,
                        help='seconds to wait for answers after a scene')
    parser.add_argument('--only', choices=['windows', 'scenes'])
    ours, options = parser.parse_known_args()
    ours.directory.mkdir(parents=True)
    recorder = Recorder(ours.directory, ours.wminspect, options)

    if ours.only != 'scenes':
        data = ours.directory / 'data'
        (data / 'applications').mkdir(parents=True)
        (data / made_up.PROJECT).mkdir()
        for id, name, cls, categories in made_up.APPS:
            (data / f'applications/{id}.desktop').write_text(
                f'[Desktop Entry]\nType=Application\nName={name}\nExec=true\n'
                f'StartupWMClass={cls}\nCategories={categories}\n')
        with Desk({'XDG_DATA_HOME': str(data), 'XDG_DATA_DIRS': str(data)}) as desk:
            desk.do(*({'op': 'open', 'at': [20 + i, 20 + i], **window}
                      for i, window in enumerate(made_up.WINDOWS)), nap(800))
            for decision, rules in about_windows(ours.sheets).items():
                (data / f'{decision}.rule').write_text(rules)
                recorder.truth(decision, (
                    (other, desk.ids[window['name']], window[other])
                    for window in made_up.WINDOWS
                    for other in ('role', 'purpose', 'related', 'distraction')
                    if window[other] is not None))
                recorder.list(desk, decision, '-r', data / f'{decision}.rule', '--project',
                              data / made_up.PROJECT, '--goal', made_up.GOAL)

    if ours.only != 'windows':
        for name, (sheet, before, steps, answers) in SCENES.items():
            with Desk() as desk:
                desk.do(*before)
                recorder.watch(desk, name, ours.patience, lambda: play(desk, steps),
                               '-r', ours.sheets / f'{sheet}.rule')
                recorder.truth(name, ((decision, desk.ids[window], answer)
                                      for decision, window, answer in answers))


if __name__ == '__main__':
    main()
