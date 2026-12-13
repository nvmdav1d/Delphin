//! Panes close when their process ends.

use std::time::{Duration, Instant};

use delphin_config::{default_config_path, load_config};
use gpui::{TestAppContext, VisualTestContext};

use super::*;
use crate::actions::{NewTab, SplitVertical};
use crate::quick_terminal::{QuickTerminalController, QuickTerminalView};
use crate::test_support::{init_app, open_workspace, sandbox};

fn run<R>(
    ws: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> R {
    let out = cx.update(|window, cx| ws.update(cx, |ws, cx| f(ws, window, cx)));
    cx.run_until_parked();
    out
}

fn tab_count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, _| ws.tabs.len())
}

fn pane_count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, _| ws.tabs[ws.active_tab].root.leaf_count())
}

fn pane_id(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.active_pane_id(cx).unwrap())
}

/// Wait in real time for output that arrives from a PTY thread.
fn wait_for(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(cx) {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn exiting_the_shell_closes_its_pane(cx: &mut TestAppContext) {
    let _fx = sandbox("");
    let (ws, cx) = open_workspace(cx);
    cx.dispatch_action(NewTab);
    cx.dispatch_action(SplitVertical);
    assert_eq!((tab_count(&ws, cx), pane_count(&ws, cx)), (2, 2));
    let background = ws.read_with(cx, |ws, cx| {
        ws.tabs[0]
            .active_pane
            .read(cx)
            .terminal
            .read(cx)
            .pane_id
            .clone()
    });
    let type_exit = |id: &str, cx: &mut VisualTestContext| {
        assert!(run(&ws, cx, |ws, _, cx| ws
            .write_bytes_to_pane(id, b"exit\n", cx)));
    };

    // A split pane goes away and its sibling stays.
    let id = pane_id(&ws, cx);
    type_exit(&id, cx);
    wait_for(cx, |cx| pane_count(&ws, cx) == 1);

    // A background tab closes without changing which pane is active.
    let active = pane_id(&ws, cx);
    type_exit(&background, cx);
    wait_for(cx, |cx| tab_count(&ws, cx) == 1);
    assert_eq!(pane_id(&ws, cx), active);
}

#[gpui::test]
fn failed_commands_keep_their_pane(cx: &mut TestAppContext) {
    let _fx = sandbox("");
    let (ws, cx) = open_workspace(cx);
    // The fake shell ignores `-c`, so commands need a real one.
    run(&ws, cx, |ws, _, cx| {
        ws.config.shell = "/bin/sh".into();
        ws.open_tab_in(None, Some("exit 3".into()), cx);
    });
    wait_for(cx, |cx| {
        ws.read_with(cx, |ws, cx| {
            ws.tabs[1].active_pane.read(cx).terminal.read(cx).exited
        })
    });
    assert_eq!(tab_count(&ws, cx), 2);

    // A command that succeeds takes its pane with it.
    run(&ws, cx, |ws, _, cx| {
        ws.open_tab_in(None, Some("true".into()), cx)
    });
    wait_for(cx, |cx| tab_count(&ws, cx) == 2);
}

#[gpui::test]
fn exiting_the_shell_closes_the_quick_terminal(cx: &mut TestAppContext) {
    let _fx = sandbox("");
    init_app(cx);
    let (cfg, _) = load_config(&default_config_path());
    let style = Workspace::terminal_style_from_config(&cfg, true, 0.0);
    let options = Workspace::spawn_options_from_config(&cfg, "", None, None);
    let mut qt = QuickTerminalController::default();
    cx.update(|cx| qt.toggle(options.clone(), style.clone(), 0.5, false, cx));
    cx.run_until_parked();

    let handle = cx.update(|cx| cx.windows()[0].downcast::<QuickTerminalView>().unwrap());
    handle
        .update(cx, |qt, _, cx| {
            let view = qt.view.as_ref().unwrap().read(cx);
            view.terminal.read(cx).write_bytes(b"exit\n".to_vec());
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while cx.update(|cx| !cx.windows().is_empty()) {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}
