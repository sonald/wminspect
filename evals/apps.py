#!/usr/bin/env python3
"""Put the questions of the built-in sheets about real applications and record the answers.

    python3 evals/apps.py DIR --manager kwin_x11 --provider local --provider-url URL
    python3 evals/cases.py add evals/apps.jsonl DIR/*.jsonl --source apps

The applications are the ones a Deepin desktop has; what is not installed is left out. They run
on an X server, a session bus and a home of their own and are gone afterwards. Their documents
are made up. Look at the titles before sending them anywhere: applications like to show paths
and names of the machine."""

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

import windows as made_up
from desk import QUIET, ROOT, TARGET, Recorder, about_windows, private_server
from windows import NO, UNCLEAR, YES

PAGES = {
    'lost': 'Lost wake-ups with condition variables — a worked example',
    'cat': 'Cat falls off shelf (compilation) - VideoHub',
    'issue': 'scheduler loses a wake-up under load · Issue #41 · tidepool',
    'mail': 'Inbox (3) - Mail',
    'shop': 'Standing desks | reef-shop',
}
CHROME = ['google-chrome', '--user-data-dir=chrome', '--no-first-run', '--disable-gpu',
          '--no-default-browser-check', '--disable-background-networking', '--disable-sync',
          '--password-store=basic', '--proxy-server=127.0.0.1:9', '--new-window']
APPLICATIONS = [
    ['xterm', '-e', 'vim', '--cmd', 'set title', 'tidepool/src/wakeup_queue.rs'],
    ['xterm', '-T', 'cargo test -p tidepool-sched', '-e', 'sleep', '600'],
    ['deepin-terminal'], ['dde-file-manager', '-n', 'tidepool'], ['deepin-compressor'],
    ['deepin-system-monitor'], ['deepin-gomoku'], ['deepin-lianliankan'], ['gcr-viewer'],
    ['fcitx5-configtool'], ['xmessage', 'tided: segmentation fault'], ['onboard'],
]
# What is right: a pattern for title, class and instance, then role, purpose, related and, from 0
# to 4, distraction. None where people would disagree. The first match counts.
RIGHT = [
    (r'^Qt Selection Owner|^Chromium clipboard|^KWin|^Openbox', 'other', None, None, None),
    (r'^Lost wake-ups', 'application', 'reading', YES, 0),
    (r'^Cat falls', 'application', 'entertainment', NO, 4),
    (r'^scheduler loses', 'application', None, YES, 0),
    (r'^Inbox', 'application', 'communication', UNCLEAR, None),
    (r'^Standing desks', 'application', None, NO, None),
    (r'^wakeup_queue.rs', 'application', 'programming', YES, 0),
    (r'^cargo test', 'application', 'debugging', YES, 0),
    (r'^五子棋|^连连看', 'application', 'entertainment', NO, 4),
    (r'^系统监视器|^归档管理器|^证书查看器', 'application', 'other', None, None),
    (r'^xmessage', 'dialog', None, UNCLEAR, None),
    (r'^Terminal - 终端', 'application', None, UNCLEAR, None),
    (r'^tidepool', 'application', None, YES, None),
    # Helpers nobody ever sees. They only have the name of their application, and what gives
    # them away, their size, is not among the inputs.
    (r'^终端|^[Oo]nboard|^dde-file-dialog|^google-chrome', None, None, None, None),
    (r'^\|\|$', UNCLEAR, None, UNCLEAR, None),
]


class Session:
    """Real applications, cut off from the session of whoever runs this."""

    def __init__(self, home, manager):
        self.home = home
        (home / 'tidepool/src').mkdir(parents=True)
        (home / 'tidepool/src/wakeup_queue.rs').write_text('fn main() {}\n')
        for name, title in PAGES.items():
            (home / f'{name}.html').write_text(
                f'<!doctype html><meta charset=utf-8><title>{title}</title><h1>{title}</h1>')
        runtime = home / '.runtime'
        runtime.mkdir(mode=0o700)
        server, display = private_server('1920x1080')
        self.env = {
            'PATH': '/usr/bin:/bin', 'LANG': 'zh_CN.UTF-8', 'HOME': str(home), 'USER': 'sam',
            'LOGNAME': 'sam', 'XDG_RUNTIME_DIR': str(runtime), 'XDG_SESSION_TYPE': 'x11',
            'XDG_CURRENT_DESKTOP': 'Deepin', 'DISPLAY': display, 'QT_QPA_PLATFORM': 'xcb',
            'LIBGL_ALWAYS_SOFTWARE': '1', 'NO_AT_BRIDGE': '1'}
        bus = subprocess.Popen(['dbus-daemon', '--session', '--print-address=1', '--nofork'],
                               env=self.env, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, start_new_session=True)
        self.env['DBUS_SESSION_BUS_ADDRESS'] = bus.stdout.readline().strip()
        self.processes = [server, bus]
        if manager == 'treeland':
            self.start_treeland()
        else:
            self.start(manager)
            time.sleep(3)

    def start(self, *command):
        if shutil.which(command[0], path=self.env['PATH']):
            self.processes.append(subprocess.Popen(
                command, env=self.env, cwd=self.home, stdin=subprocess.DEVNULL,
                start_new_session=True, **QUIET))

    def start_treeland(self):
        """Deepin's Wayland compositor without a screen. The applications go to its Xwayland."""
        x11 = {'DISPLAY', 'QT_QPA_PLATFORM', 'XDG_SESSION_TYPE'}
        env = {name: value for name, value in self.env.items() if name not in x11}
        env.update(WLR_BACKENDS='headless', WLR_RENDERER='pixman', XDG_SESSION_TYPE='wayland')
        compositor = subprocess.Popen(['treeland'], env=env, cwd=self.home, start_new_session=True,
                                      stdin=subprocess.DEVNULL, **QUIET)
        self.processes.append(compositor)
        time.sleep(6)
        found = subprocess.run(['pgrep', '-a', '-g', str(compositor.pid), 'Xwayland'],
                               capture_output=True, text=True).stdout
        display = re.search(r' (:\d+) ', found)
        if not display:
            sys.exit('treeland did not start an Xwayland')
        self.env.update(DISPLAY=display[1], XAUTHORITY=re.search(r'-auth (\S+)', found)[1])

    def open_everything(self):
        self.start(*CHROME, f'file://{self.home}/lost.html')
        time.sleep(4)
        for name in list(PAGES)[1:]:
            self.start(*CHROME, f'file://{self.home}/{name}.html')
        for application in APPLICATIONS:
            self.start(*application)
        time.sleep(12)

    def input(self, *what):
        subprocess.run(['xdotool', *map(str, what)], env=self.env, timeout=20, **QUIET)
        time.sleep(0.4)

    def find(self, title):
        """The visible windows with this in their title or class."""
        for by in ('--name', '--class'):
            done = subprocess.run(['xdotool', 'search', '--onlyvisible', by, title], env=self.env,
                                  capture_output=True, text=True)
            if done.stdout.split():
                return done.stdout.split()
        return []

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for sent in (signal.SIGTERM, signal.SIGKILL):
            for process in reversed(self.processes):
                try:
                    os.killpg(process.pid, sent)
                except ProcessLookupError:
                    pass
            time.sleep(1)
        for process in self.processes:
            process.wait()


def work(session):
    """Half a minute of somebody using them: switching, menus, dialogs, moving and resizing."""
    for title in ('Lost wake-ups', 'deepin-terminal', '五子棋', 'Inbox', 'deepin-compressor') * 2:
        for window in session.find(title)[-1:]:
            session.input('windowactivate', '--sync', window)
            session.input('mousemove', '--window', window, 300, 200)
            session.input('click', 3)
            session.input('key', 'Escape')
    for window in session.find('Lost wake-ups')[-1:]:
        session.input('windowactivate', '--sync', window)
        session.input('key', 'ctrl+o')
        time.sleep(2)
        session.input('key', 'Escape')
    for window in session.find('deepin-compressor')[-1:]:
        session.input('windowactivate', '--sync', window)
        # KWin moves windows with Meta and the left button and resizes them with the right one.
        session.input('mousemove', '--window', window, 300, 200)
        for button in (1, 3):
            session.input('keydown', 'super', 'mousedown', button)
            for step in range(40):
                back = 1 if step // 10 % 2 else -1
                subprocess.run(['xdotool', 'mousemove_relative', '--', str(12 * back), str(6 * back)],
                               env=session.env, **QUIET)
            session.input('mouseup', button, 'keyup', 'super')


def judge(recorder, name):
    """Write the right answers next to a recording, as far as RIGHT knows them."""
    done = subprocess.run([recorder.wminspect, 'replay', recorder.directory / f'{name}.jsonl',
                           '--questions'], capture_output=True, text=True, check=True)
    answers, unknown = [], set()
    for line in done.stdout.splitlines():
        case = json.loads(line)
        said = [case['state'].get(field) for field in ('window.title', 'wm.class', 'wm.instance')]
        text = '|'.join(part if isinstance(part, str) else '' for part in said)
        right = next((right for pattern, *right in RIGHT if re.search(pattern, text)), None)
        column = {'role': 0, 'purpose': 1, 'related': 2, 'distraction': 3}.get(case['decision'])
        if right is None:
            unknown.add(text)
        elif column is not None and right[column] is not None:
            answers += [(case['decision'], window, right[column]) for window in case['windows']]
    recorder.truth(name, answers)
    if unknown:
        print(f'  RIGHT says nothing about {sorted(unknown)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('directory', type=Path, help='a new directory for the recordings')
    parser.add_argument('--manager', default='kwin_x11',
                        help='an X11 window manager, or treeland')
    parser.add_argument('--sheets', type=Path, default=ROOT / 'sheets')
    parser.add_argument('--wminspect', type=Path, default=TARGET / 'wminspect')
    ours, options = parser.parse_known_args()
    ours.directory.mkdir(parents=True)
    directory = ours.directory.resolve()
    recorder = Recorder(directory, ours.wminspect, options)
    task = ['--project', directory / 'home' / made_up.PROJECT, '--goal', made_up.GOAL]
    with Session(directory / 'home', ours.manager) as session:
        session.open_everything()
        for decision, rules in about_windows(ours.sheets).items():
            (directory / f'{decision}.rule').write_text(rules)
            recorder.list(session, decision, '-r', directory / f'{decision}.rule', *task)
            judge(recorder, decision)
        sheets = [part for name in ('semantic-clean', 'project-windows', 'focus-changes',
                                    'brief-windows', 'resize-loops')
                  for part in ('-r', ours.sheets / f'{name}.rule')]
        recorder.watch(session, 'work', 3, lambda: work(session), *sheets, *task)
    shutil.rmtree(directory / 'home')


if __name__ == '__main__':
    main()
