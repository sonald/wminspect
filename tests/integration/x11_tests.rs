//! The v1 view against a real X server.

use crate::common::{TestDisplay, WindowSpec};

fn listing(output: std::process::Output) -> Vec<String> {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn default_view_shows_every_root_child_unfiltered() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let shown = display.client.open(&WindowSpec {
        title: "编辑器 — wminspect",
        geometry: Some((10, 20, 300, 200)),
        ..Default::default()
    });
    let hidden = display.client.open(&WindowSpec {
        title: "tiny dock",
        geometry: Some((0, 0, 1, 1)),
        unmapped: true,
        ..Default::default()
    });

    let lines = listing(display.wminspect().output().unwrap());
    assert_eq!(
        lines,
        [
            format!("0: 0x{shown:x}(编辑器 — wminspect) 300x200+10+20 Viewable"),
            format!("1: 0x{hidden:x}(tiny dock) 1x1+0+0 Unmapped"),
        ]
    );

    let lines = listing(display.wminspect().arg("--only-mapped").output().unwrap());
    assert_eq!(lines.len(), 1);
}

#[test]
fn clients_only_lists_clients_not_their_frames() {
    let Some(display) = TestDisplay::start_with_openbox() else {
        return;
    };
    let client = display.client.open(&WindowSpec {
        title: "managed",
        class: Some(("demo", "Demo")),
        ..Default::default()
    });
    display.client.wait_for("reparenting", |c| {
        c.parent(client) != c.root && c.has_property(client, "WM_STATE")
    });

    let lines = listing(display.wminspect().arg("-C").output().unwrap());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&format!("0x{client:x}(managed)")));

    // The default view stays the raw tree: the frame is there, the client is not.
    let tree = listing(display.wminspect().output().unwrap());
    let frame = display.client.parent(client);
    assert!(
        tree.iter()
            .any(|line| line.contains(&format!("0x{frame:x}(")))
    );
    assert!(
        !tree
            .iter()
            .any(|line| line.contains(&format!("0x{client:x}(")))
    );
}

#[test]
fn clients_only_works_without_an_ewmh_window_manager() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let client = display.client.open(&WindowSpec {
        title: "icccm client",
        ..Default::default()
    });
    display.client.set_text(client, "WM_STATE", "\x01");
    display.client.open(&WindowSpec {
        title: "not a client",
        ..Default::default()
    });

    let lines = listing(display.wminspect().arg("-C").output().unwrap());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("icccm client"));
}

#[cfg(feature = "x11")]
#[test]
fn missing_server_is_an_error_not_a_panic() {
    let output = assert_cmd::Command::new(env!("CARGO_BIN_EXE_wminspect"))
        .env("DISPLAY", ":4242")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("cannot connect to the X11 server"),
        "{stderr}"
    );
}
