use super::rows::{
    Action, CommandInfo, Run, Source, action_rows, assemble, binding_rows, command_rows, shown,
};
use super::*;
use crate::server::input::{Binding, BindingSource, KeyTables, parse_key};
use crate::server::keymenu;
use crate::server::listview;
use crate::server::picker;
use crate::server::render::Screen;
use crate::server::status;
use std::time::Instant;

fn key(name: &str) -> Key {
    parse_key(name).expect("key")
}

fn bind(t: &mut KeyTables, table: &str, k: &str, cmd: &[&str]) {
    let argv = cmd.iter().map(|s| s.to_string()).collect();
    t.insert(
        table,
        key(k),
        Binding::new(vec![argv], false, BindingSource::Default),
    );
}

fn tables() -> KeyTables {
    let mut t = KeyTables::default();
    bind(&mut t, "prefix", "c", &["new-window"]);
    bind(&mut t, "prefix", "z", &["resize-pane", "-Z"]);
    t
}

fn bindings(t: &KeyTables) -> Vec<rows::Row> {
    binding_rows(
        "prefix",
        keymenu::build_rows(t, "prefix", &|s| s.to_string()),
    )
}

fn command(name: &str, needs_args: bool) -> CommandInfo {
    CommandInfo {
        argv: name.split(' ').map(String::from).collect(),
        usage: String::new(),
        desc: None,
        needs_args,
    }
}

fn action(name: &str, title: &str) -> Action {
    Action {
        name: name.into(),
        title: title.into(),
        id: 1,
        args: Vec::new(),
    }
}

fn texts(rows: &[rows::Row]) -> Vec<String> {
    rows.iter().map(rows::Row::haystack).collect()
}

#[test]
fn palette_rows_sources() {
    let t = tables();
    let rows = assemble(
        bindings(&t),
        action_rows(&[action("deploy", "Deploy staging")]),
        command_rows(vec![
            command("rename-window", true),
            command("kill-pane", false),
        ]),
    );
    let got: Vec<(&str, &str, Option<&str>)> = rows
        .iter()
        .map(|r| (r.source.tag(), r.title.as_str(), r.key.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("key", "new-window", Some("prefix c")),
            ("key", "resize-pane -Z", Some("prefix z")),
            ("action", "Deploy staging", None),
            ("cmd", "rename-window", None),
            ("cmd", "kill-pane", None),
        ]
    );
}

#[test]
fn palette_dedup_binding_command() {
    let t = tables();
    let rows = assemble(
        bindings(&t),
        Vec::new(),
        command_rows(vec![
            command("resize-pane -Z", false),
            command("resize-pane", false),
            command("new-window", false),
        ]),
    );
    let cmds: Vec<&str> = rows
        .iter()
        .filter(|r| r.source == Source::Cmd)
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(cmds, ["resize-pane"], "only exact argv matches dedup");
}

#[test]
fn palette_recent_first() {
    let rows = assemble(
        Vec::new(),
        Vec::new(),
        command_rows(vec![
            command("a", false),
            command("b", false),
            command("c", false),
        ]),
    );
    let t = texts(&rows);
    let mut palettes = Palettes::default();
    palettes.note_run("cmd:c");
    palettes.note_run("cmd:b");
    assert_eq!(shown(&rows, &t, "", &palettes.recent), [1, 2, 0]);
    palettes.note_run("cmd:c");
    assert_eq!(shown(&rows, &t, "", &palettes.recent), [2, 1, 0]);
    assert_eq!(
        shown(&rows, &t, "a", &palettes.recent),
        [0],
        "a query ignores recents"
    );
}

#[test]
fn recent_keeps_ten() {
    let mut palettes = Palettes::default();
    for i in 0..15 {
        palettes.note_run(&format!("cmd:{i}"));
    }
    assert_eq!(palettes.recent.len(), 10);
    assert_eq!(palettes.recent[0], "cmd:14");
}

#[test]
fn palette_unicode_filter() {
    let rows = assemble(
        Vec::new(),
        action_rows(&[action("g", "Grüße"), action("h", "other")]),
        Vec::new(),
    );
    let t = texts(&rows);
    assert_eq!(shown(&rows, &t, "grüß", &[]), [0]);
    assert_eq!(shown(&rows, &t, "GRÜ", &[]), [0]);
    assert_eq!(shown(&rows, &t, "GRÜSS", &[]), Vec::<usize>::new());
    let (_, hits) = listview::matches("grüß", &t[0]).expect("match");
    assert_eq!(hits, [0, 1, 2, 3]);
    let cjk = action_rows(&[action("c", "日本語を開く")]);
    let t = texts(&cjk);
    let (_, hits) = listview::matches("語開", &t[0]).expect("match");
    assert_eq!(hits, [2, 4]);
}

/// Opening, one keystroke and one render over 5000 actions each stay under
/// 16 ms. CI runs this in release (`cargo test --release --lib
/// palette_perf`); an unoptimised build is several times slower, so there it
/// only has to finish.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn palette_perf_5000_rows() {
    let (mut state, client) = keymenu::tests::client_state();
    for i in 0..5000 {
        let title = format!("Synthetic entry number {i} for load");
        add_action(&mut state, action(&format!("a{i}"), &title));
    }
    let timed = |what: &str, took: std::time::Duration| {
        if !cfg!(debug_assertions) {
            assert!(took.as_millis() < 16, "{what}: {took:?}");
        }
    };
    let start = Instant::now();
    open(&mut state, client, None).expect("open");
    timed("open", start.elapsed());
    let start = Instant::now();
    press_key(&mut state, client, "9");
    timed("keystroke", start.elapsed());
    assert!(!state.palettes.open[&client].shown.is_empty());
    let p = &state.palettes.open[&client];
    let view = draw::View {
        title: "Command palette",
        rows: &p.rows,
        texts: &p.texts,
        shown: &p.shown,
        ui: &p.ui,
    };
    let mut screen = Screen::new(120, 40);
    let start = Instant::now();
    draw::render(&mut screen, &view, status::parse_style("bg=yellow"));
    timed("render", start.elapsed());
}

#[test]
fn palette_command_needs_args() {
    let run = Run::Command {
        argv: vec!["rename-window".into()],
        needs_args: true,
    };
    assert_eq!(
        route_run(&run),
        Some(Routed::Command(
            vec![vec![
                "command-prompt".into(),
                "-I".into(),
                "rename-window ".into()
            ]],
            Dialect::Grofe
        ))
    );
    let run = Run::Command {
        argv: vec!["next-pane".into()],
        needs_args: false,
    };
    assert_eq!(
        route_run(&run),
        Some(Routed::Command(
            vec![vec!["next-pane".into()]],
            Dialect::Grofe
        ))
    );
    let run = Run::Action("deploy".into());
    assert_eq!(
        route_run(&run),
        Some(Routed::Command(
            vec![vec!["action".into(), "deploy".into()]],
            Dialect::Grofe
        ))
    );
}

#[test]
fn command_infos_know_which_verbs_need_arguments() {
    let infos = command_infos();
    let find = |n: &str| infos.iter().find(|c| c.argv == [n]).expect(n);
    assert!(find("rename-window").needs_args);
    assert!(!find("kill-pane").needs_args);
    assert!(find("rename-window").usage.contains("new-name"));
    assert!(infos.iter().all(|c| !c.argv[0].starts_with("__")));
    assert!(infos.iter().all(|c| c.argv[0] != "lua-call"));
}

/// The palette drawn for `query` on a `size` screen, as lines of text and
/// the screen itself.
fn render_for(rows: &[rows::Row], query: &str, size: (u16, u16)) -> (Vec<String>, Screen) {
    let texts = texts(rows);
    let shown = shown(rows, &texts, query, &[]);
    let ui = ListState {
        query: query.to_string(),
        ..ListState::default()
    };
    let view = draw::View {
        title: "Command palette",
        rows,
        texts: &texts,
        shown: &shown,
        ui: &ui,
    };
    let mut screen = Screen::new(size.0, size.1);
    draw::render(
        &mut screen,
        &view,
        status::parse_style("bg=yellow,fg=black"),
    );
    let lines = screen
        .cells
        .chunks(usize::from(size.0))
        .map(|r| {
            r.iter()
                .map(|c| c.c)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    (lines, screen)
}

fn described(t: &mut KeyTables, k: &str, cmd: &[&str], desc: &str) {
    bind(t, "prefix", k, cmd);
    let mut b = t.exact("prefix", &key(k)).cloned().expect("bound");
    b.desc = Some(desc.to_string());
    t.insert("prefix", key(k), b);
}

fn golden_rows() -> Vec<rows::Row> {
    let mut t = KeyTables::default();
    described(
        &mut t,
        "%",
        &["split-window", "-h"],
        "Split the pane horizontally",
    );
    described(
        &mut t,
        "z",
        &["resize-pane", "-Z"],
        "Toggle the zoom of the pane",
    );
    let mut infos = vec![
        command("split-window", false),
        command("select-pane", false),
    ];
    infos[0].usage = "[-bdefhIPvZ] [-c start-directory] [shell-command]".into();
    assemble(
        bindings(&t),
        action_rows(&[action("split", "Split deploy logs")]),
        command_rows(infos),
    )
}

#[test]
fn palette_render() {
    let (lines, screen) = render_for(&golden_rows(), "spl", (64, 12));
    let got = lines.join("\n") + "\n";
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/server/palette/render.golden");
    if std::env::var_os("PALETTE_GOLDEN_REGEN").is_some() {
        std::fs::write(&path, &got).expect("write golden");
    }
    let want = std::fs::read_to_string(&path).expect("golden");
    assert_eq!(got, want);
    // The matched letters of the first row are marked.
    let marked = |c: &crate::server::pane::SnapCell| {
        c.flags.contains(
            crate::server::pane::CellFlags::BOLD | crate::server::pane::CellFlags::UNDERLINE,
        )
    };
    let row = lines
        .iter()
        .position(|l| l.contains("Split the pane"))
        .expect("row");
    let cols = usize::from(screen.cols);
    let cells = &screen.cells[row * cols..(row + 1) * cols];
    let at = lines[row].chars().position(|c| c == 'S').expect("title");
    assert!(marked(&cells[at]) && marked(&cells[at + 1]) && marked(&cells[at + 2]));
    assert!(!marked(&cells[at + 3]));
}

#[test]
fn no_match_row_and_narrow_client() {
    let (lines, _) = render_for(&golden_rows(), "qqq", (64, 12));
    assert!(lines.iter().any(|l| l.contains("no match")), "{lines:#?}");
    // Under 40 columns the box takes the whole width.
    let (lines, _) = render_for(&golden_rows(), "", (30, 12));
    let top = lines.iter().find(|l| l.contains('╭')).expect("frame");
    assert!(top.starts_with('╭') && top.ends_with('╮'), "{top:?}");
}

#[test]
fn long_titles_are_cut_with_an_ellipsis() {
    let long = "a very long title that cannot possibly fit the palette's frame width at all";
    let rows = action_rows(&[action("x", long)]);
    let (lines, _) = render_for(&rows, "", (50, 12));
    let row = lines
        .iter()
        .find(|l| l.contains("a very long"))
        .expect("row");
    assert!(row.contains("…"), "{row:?}");
    assert!(row.contains("action"), "the tag keeps its column: {row:?}");
}

fn press_key(state: &mut State, client: ClientId, name: &str) -> Option<Routed> {
    PaletteHook.on_input(state, client, &Input::Key(key(name)), Instant::now())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typing_filters_and_enter_runs_the_selection() {
    let (mut state, client) = keymenu::tests::client_state();
    open(&mut state, client, None).expect("open");
    for c in "show-hooks".chars() {
        press_key(&mut state, client, &c.to_string());
    }
    let routed = press_key(&mut state, client, "Enter");
    assert_eq!(
        routed,
        Some(Routed::Command(
            vec![vec!["show-hooks".into()]],
            Dialect::Grofe
        ))
    );
    assert!(!state.palettes.is_open(client), "Enter closes it");
    assert_eq!(state.palettes.recent, ["cmd:show-hooks"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn escape_and_c_g_close_without_running() {
    let (mut state, client) = keymenu::tests::client_state();
    for close_key in ["Escape", "C-g", "C-c"] {
        open(&mut state, client, None).expect("open");
        assert_eq!(
            press_key(&mut state, client, close_key),
            Some(Routed::Consumed)
        );
        assert!(!state.palettes.is_open(client), "{close_key}");
    }
    assert!(state.palettes.recent.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn navigation_keys_and_the_wheel_move_the_selection() {
    use crate::server::input::{Mouse, MouseKind};
    let (mut state, client) = keymenu::tests::client_state();
    open(&mut state, client, None).expect("open");
    let selected = |s: &State| s.palettes.open[&client].ui.selected;
    for (name, want) in [("Down", 1), ("C-n", 2), ("Up", 1), ("C-p", 0)] {
        press_key(&mut state, client, name);
        assert_eq!(selected(&state), want, "{name}");
    }
    let wheel = |kind| {
        Input::Mouse(Mouse {
            kind,
            col: 0,
            row: 0,
            mods: Mods::default(),
        })
    };
    PaletteHook.on_input(
        &mut state,
        client,
        &wheel(MouseKind::WheelDown),
        Instant::now(),
    );
    assert_eq!(selected(&state), 1);
    PaletteHook.on_input(
        &mut state,
        client,
        &wheel(MouseKind::WheelUp),
        Instant::now(),
    );
    assert_eq!(selected(&state), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enter_on_no_match_does_nothing() {
    let (mut state, client) = keymenu::tests::client_state();
    open(&mut state, client, None).expect("open");
    for c in "qqqqzzzz".chars() {
        press_key(&mut state, client, &c.to_string());
    }
    assert_eq!(
        press_key(&mut state, client, "Enter"),
        Some(Routed::Consumed)
    );
    assert!(state.palettes.is_open(client), "stays open");
    assert!(state.palettes.recent.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_closes_the_key_menu_and_the_picker() {
    let (mut state, client) = keymenu::tests::client_state();
    keymenu::open(&mut state, client, "prefix").expect("menu");
    picker::open(&mut state, client).expect("picker");
    open(&mut state, client, None).expect("palette");
    assert!(!state.keymenus.is_open(client));
    assert!(!state.pickers.is_open(client));
    assert!(state.palettes.is_open(client));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_closes_the_settings_menu() {
    let (mut state, client) = keymenu::tests::client_state();
    crate::server::settings::overlay::open(&mut state, client).expect("settings");
    assert!(state.settings_menus.is_open(client));
    open(&mut state, client, None).expect("palette");
    assert!(!state.settings_menus.is_open(client));
    assert!(state.palettes.is_open(client));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_client_has_its_own_filter() {
    use crate::server::clients::AttachRequest;
    let (mut state, first) = keymenu::tests::client_state();
    let second = clients::attach(
        &mut state,
        AttachRequest {
            ctx: crate::protocol::ClientCtx {
                client: None,
                ..crate::server::test_ctx()
            },
            size: (100, 40),
            term: "xterm".into(),
            caps: Default::default(),
            pid: None,
            target: Some("a".into()),
            detach_others: false,
            nest: false,
            tty: None,
            created: false,
            extras: Default::default(),
        },
    )
    .expect("attach")
    .id;
    open(&mut state, first, None).expect("open");
    open(&mut state, second, None).expect("open");
    press_key(&mut state, first, "k");
    assert_eq!(state.palettes.open[&first].ui.query, "k");
    assert_eq!(state.palettes.open[&second].ui.query, "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn table_option_limits_rows_to_bindings() {
    let (mut state, client) = keymenu::tests::client_state();
    open(&mut state, client, Some("root")).expect("open");
    let rows = &state.palettes.open[&client].rows;
    assert!(rows.iter().all(|r| r.source == Source::Key), "{rows:?}");
    assert!(open(&mut state, client, Some("no-such-table")).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actions_replace_by_name_and_go_with_their_callback() {
    let (mut state, _) = keymenu::tests::client_state();
    assert_eq!(add_action(&mut state, action("deploy", "One")), None);
    assert_eq!(add_action(&mut state, action("deploy", "Two")), Some(1));
    assert_eq!(state.palettes.actions.len(), 1);
    assert_eq!(state.palettes.actions[0].title, "Two");
    forget_action(&mut state, 1);
    assert!(state.palettes.actions.is_empty());
}

#[test]
fn destructive_commands_ask_first() {
    for verb in ["kill-server", "kill-session", "kill-window", "kill-pane"] {
        let run = Run::Command {
            argv: vec![verb.into()],
            needs_args: false,
        };
        let Some(Routed::Command(cmds, _)) = route_run(&run) else {
            panic!("{verb}");
        };
        assert_eq!(cmds[0][0], "confirm-before", "{verb}");
        assert_eq!(cmds[0].last().map(String::as_str), Some(verb));
    }
}

#[test]
fn a_command_shows_its_default_description_and_not_its_usage_in_search() {
    let infos = command_infos();
    let find = |n: &str| infos.iter().find(|c| c.argv == [n]).expect(n);
    assert_eq!(
        find("new-window").desc.as_deref(),
        Some("Create a new window")
    );
    assert_eq!(find("rename-window").desc, None);
    let rows = command_rows(infos);
    let t = texts(&rows);
    let at = |n: &str| rows.iter().position(|r| r.title == n).expect(n);
    assert!(t[at("new-window")].contains("Create a new window"));
    assert_eq!(t[at("rename-window")], "rename-window");
    assert!(
        rows[at("rename-window")].detail.contains("new-name"),
        "usage is still shown"
    );
    assert!(!shown(&rows, &t, "new-name", &[]).contains(&at("rename-window")));
}

#[test]
fn a_narrow_client_drops_the_tag_and_key_columns() {
    let rows = binding_rows(
        "prefix",
        keymenu::build_rows(
            &{
                let mut t = KeyTables::default();
                bind(&mut t, "prefix", "C-Space", &["command-palette"]);
                t
            },
            "prefix",
            &|s| s.to_string(),
        ),
    );
    for cols in 5..40 {
        let (lines, _) = render_for(&rows, "", (cols, 10));
        assert!(!lines.is_empty(), "{cols}");
    }
    let (lines, _) = render_for(&rows, "", (20, 10));
    assert!(
        lines.iter().any(|l| l.contains("command-palette")),
        "{lines:#?}"
    );
    let (lines, _) = render_for(&rows, "", (64, 10));
    assert!(
        lines.iter().any(|l| l.contains("prefix C-Space")),
        "{lines:#?}"
    );
}

#[test]
fn matched_wide_characters_are_marked_at_their_columns() {
    use crate::server::pane::CellFlags;
    let rows = action_rows(&[action("c", "日本語を開く")]);
    let (_, screen) = render_for(&rows, "語開", (64, 10));
    // The last such cell: the query line above the row holds the same chars.
    let col_of = |c: char| screen.cells.iter().rposition(|x| x.c == c).expect("drawn");
    let marked = |c: char| {
        screen.cells[col_of(c)]
            .flags
            .contains(CellFlags::BOLD | CellFlags::UNDERLINE)
    };
    assert!(marked('語'));
    assert!(marked('開'));
    assert!(!marked('日') && !marked('を'));
    assert_eq!(col_of('語') - col_of('日'), 4);
    assert_eq!(col_of('開') - col_of('語'), 4);
}
