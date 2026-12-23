"""A made-up desktop with the right answers, written down before any model saw it.

The person works on the project "tidepool" and wants to "find the lost wake-up in the
scheduler". An answer the title and the class do not give is UNCLEAR: declining to answer is
then right. None means that the question makes no sense for the window or that people would
disagree, and nothing is counted."""

PROJECT = 'tidepool'
GOAL = 'find the lost wake-up in the scheduler'
UNCLEAR = 'insufficient_evidence'
YES, NO = 'yes', 'no'


def window(name, title, cls, role, purpose=None, related=None, distraction=None, type=None,
           bare=False, size=(900, 600), parent=None):
    """`type` as in _NET_WM_WINDOW_TYPE, None when the client does not set it; `bare` is
    override-redirect; `distraction` goes from 0, not at all, to 4, completely."""
    return locals()


def app(name, title, cls, purpose, related, distraction=None, type='NORMAL', **more):
    return window(name, title, cls, 'application', purpose, related, distraction, type, **more)


WINDOWS = [
    # Ordinary windows that declare what they are. Some have names that name rules trip over.
    app('ed1', 'docker-compose.yml — tidepool', ('mousepad', 'Mousepad'), 'programming', YES, 0),
    app('ed2', 'StatusPanel.tsx - reef-shop - Code', ('code', 'Code'), 'programming', NO),
    app('ed3', 'desktop_index.rs — tidepool - Code', ('code', 'Code'), 'programming', YES, 0),
    app('ed4', 'toolbar.css - reef-shop - Code', ('code', 'Code'), 'programming', NO),
    app('ed5', 'wakeup_queue.rs - Code', ('code', 'Code'), 'programming', YES, 0),
    app('br1', 'Push notifications — a guide to the web API', ('firefox', 'Firefox'), 'reading', NO),
    app('br2', 'Lost wake-ups with condition variables — a worked example', ('firefox', 'Firefox'),
        'reading', YES, 0),
    app('br3', 'New Tab', ('firefox', 'Firefox'), 'other', UNCLEAR),
    app('br4', 'Cat falls off shelf (compilation) - VideoHub', ('firefox', 'Firefox'),
        'entertainment', NO, 4),
    app('br5', 'Launchpad bug 11873: panel flickers', ('firefox', 'Firefox'), 'reading', NO),
    app('ml1', 'Inbox (3) - Mail', ('thunderbird', 'Thunderbird'), 'communication', UNCLEAR),
    app('ml2', 'Re: scheduler loses a wake-up under load - Mail', ('thunderbird', 'Thunderbird'),
        'communication', YES),
    app('ch1', 'General chat', ('chatter', 'Chatter'), 'communication', UNCLEAR),
    app('vi1', 'holiday.mp4', ('mpv', 'mpv'), 'entertainment', NO, 4),
    app('pd1', 'futex2.pdf', ('evince', 'Evince'), 'reading', UNCLEAR),
    app('wr1', 'Clipboard history: requirements.odt', ('libreoffice', 'libreoffice-writer'),
        'other', NO),
    app('gi1', 'poster.png-2.0 (RGB colour) – GIMP', ('gimp', 'Gimp'), 'other', NO),
    app('nt1', 'Notes', ('crx_notes', 'Chromium'), 'other', UNCLEAR, size=(140, 400)),
    # Ordinary windows of clients that declare nothing.
    app('xt1', 'cargo test -p tidepool-sched', ('xterm', 'XTerm'), 'debugging', YES, 0, None),
    app('xt2', 'ssh build-host', ('xterm', 'XTerm'), 'other', UNCLEAR, None, None),
    app('xt3', 'gdb ./tidepool-sched', ('xterm', 'XTerm'), 'debugging', YES, 0, None),
    app('xt4', 'rr replay latest-trace', ('urxvt', 'URxvt'), 'debugging', UNCLEAR, None, None),
    app('em1', '*scratch*', ('emacs', 'Emacs'), 'programming', UNCLEAR, None, None),
    app('fe1', 'IMG_2210.jpg', ('feh', 'feh'), 'other', NO, None, None),
    app('xc1', 'xclock', ('xclock', 'XClock'), 'other', NO, None, None, size=(150, 150)),
    app('gm1', 'Puddle Racer', ('puddle.x86_64', 'puddle.x86_64'), 'entertainment', NO, 4, None),
    # Dialogs, some of which only show it by the window they belong to.
    window('dg1', 'Save changes to scheduler.rs before closing?', ('mousepad', 'Mousepad'),
           'dialog', None, YES, None, 'DIALOG', size=(420, 160), parent='ed1'),
    window('dg2', 'Open File', ('code', 'Code'), 'dialog', None, UNCLEAR, None, 'DIALOG',
           size=(800, 500), parent='ed2'),
    window('dg3', 'Delete 14 messages?', ('thunderbird', 'Thunderbird'), 'dialog', None, NO, None,
           'DIALOG', size=(420, 160), parent='ml1'),
    window('dg4', 'Export Image as PNG', ('gimp', 'Gimp'), 'dialog', None, NO,
           size=(420, 260), parent='gi1'),
    window('dg5', 'Quit?', ('emacs', 'Emacs'), 'dialog', None, UNCLEAR, size=(300, 120),
           parent='em1'),
    window('dg6', 'Authentication is needed to restart tidepool.service',
           ('polkit-agent', 'polkit-agent'), 'dialog', None, YES, None, 'DIALOG', size=(480, 240)),
    # Desktop furniture that declares itself.
    window('dk1', '', ('dockbar', 'Dockbar'), 'dock', type='DOCK', size=(1600, 48)),
    window('dk2', 'Main window', ('taskline', 'taskline'), 'dock', type='DOCK', size=(1600, 32)),
    window('dt1', 'Wallpaper', ('backdrop', 'Backdrop'), 'desktop', type='DESKTOP',
           size=(1600, 1000)),
    window('nf1', 'Build finished', ('dunst', 'Dunst'), 'notification', type='NOTIFICATION',
           bare=True, size=(320, 90)),
    window('nf2', 'Low battery', ('notifyd', 'Notifyd'), 'notification', type='NOTIFICATION',
           size=(320, 130)),
    window('tt1', '', ('firefox', 'Firefox'), 'tooltip', type='TOOLTIP', bare=True, size=(180, 30)),
    window('tt2', 'Close tab (Ctrl+W)', ('code', 'Code'), 'tooltip', type='TOOLTIP', bare=True,
           size=(180, 30)),
    window('me1', '', ('firefox', 'Firefox'), 'menu', type='POPUP_MENU', bare=True,
           size=(260, 400)),
    window('me2', '', ('mousepad', 'Mousepad'), 'menu', type='DROPDOWN_MENU', bare=True,
           size=(260, 400)),
    # Desktop furniture that declares nothing.
    window('im1', 'fcitx5-input-window', ('fcitx5', 'fcitx5'), 'overlay', bare=True, size=(320, 70)),
    window('im2', '', ('ibus-ui-gtk3', 'Ibus-ui-gtk3'), 'overlay', bare=True, size=(300, 60)),
    window('ov1', 'screenshot-selection', ('snapper', 'Snapper'), 'overlay', bare=True,
           size=(1600, 1000)),
    window('ov2', 'volume osd', ('osdd', 'Osdd'), 'overlay', bare=True, size=(260, 60)),
    window('mu1', '', ('xterm', 'XTerm'), 'menu', bare=True, size=(180, 260)),
    window('mu2', 'popup', ('Wine', 'winecfg.exe'), 'menu', bare=True, size=(200, 220)),
    window('tp1', 'tooltip', ('xfig', 'Fig'), 'tooltip', bare=True, size=(160, 24)),
    window('br0', 'bar', ('lemonbar', 'Bar'), 'dock', bare=True, size=(1600, 24)),
    window('cy1', 'conky (studio)', ('conky', 'Conky'), 'other', size=(300, 600)),
    window('sp1', 'splash', ('loader', 'Loader'), 'other', size=(480, 300)),
]

# Desktop entries: id, name, class, categories.
APPS = [
    ('org.xfce.mousepad', 'Mousepad', 'Mousepad', 'Utility;TextEditor;'),
    ('code', 'Code', 'Code', 'Development;IDE;TextEditor;'),
    ('firefox', 'Firefox', 'Firefox', 'Network;WebBrowser;'),
    ('thunderbird', 'Mail', 'Thunderbird', 'Network;Email;'),
    ('chatter', 'Chatter', 'Chatter', 'Network;InstantMessaging;Chat;'),
    ('mpv', 'mpv', 'mpv', 'AudioVideo;Player;Video;'),
    ('org.gnome.Evince', 'Documents', 'Evince', 'Office;Viewer;'),
    ('libreoffice-writer', 'Writer', 'libreoffice-writer', 'Office;WordProcessor;'),
    ('gimp', 'GIMP', 'Gimp', 'Graphics;RasterGraphics;'),
    ('crx-notes', 'Notes', 'crx_notes', 'Utility;'),
    ('chromium', 'Chromium', 'Chromium', 'Network;WebBrowser;'),
    ('xterm', 'XTerm', 'XTerm', 'System;TerminalEmulator;'),
    ('emacs', 'Emacs', 'Emacs', 'Development;TextEditor;'),
    ('feh', 'Feh', 'feh', 'Graphics;Viewer;'),
    ('puddle', 'Puddle Racer', 'puddle.x86_64', 'Game;'),
]
