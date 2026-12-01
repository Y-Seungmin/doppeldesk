//! An agent as the viewer and the tray show it: its name and colour from what its MCP client calls itself, and
//! whether Claude Code and Codex have doppeldesk registered (the empty screen's list).

use std::path::PathBuf;

use crate::text::W;
use crate::watch_look as look;

/// The agents with a name and colour of their own, by the whole of what their MCP client calls itself
/// (`clientInfo.name`, in lower case), only names measured or read in the client's source: another tool whose name
/// only has one of these in it is another agent. Not here, not measured: Claude Desktop (its app, 1.18286.0, names
/// one client "claude-desktop-3p", for its third-party deployments; the usual one was not found).
const FIXED: [Fixed; 7] = [
    ("claude-code", "Claude Code", (217, 119, 87)),    // measured 2026-11-30
    ("codex-mcp-client", "Codex", (127, 119, 221)),    // measured 2026-11-30
    ("gemini-cli-mcp-client", "Gemini", (66, 133, 244)), // Gemini CLI's source, not measured here
    ("antigravity-client", "Antigravity", (66, 133, 244)), // measured 2026-11-30; Gemini CLI's successor: Gemini's colour (the user, 2026-11-30)
    ("opencode", "OpenCode", (212, 83, 126)),          // measured 2026-11-30
    ("hermes-agent", "Hermes", (186, 140, 30)),        // measured 2026-11-30
    ("cursor", "Cursor", (40, 160, 180)),              // Cursor's agent, measured 2026-11-30 ("Cursor")
];

/// What its client calls itself (lower case), that agent's name, its colour.
type Fixed = (&'static str, &'static str, (u8, u8, u8));

/// The colours of other agents, none of them a fixed agent's; also those a named agent takes when its own is taken.
const OTHERS: [(u8, u8, u8); 5] = [(29, 158, 117), (140, 150, 60), (214, 92, 92), (128, 140, 170), (170, 100, 190)];

/// What an agent without a name of its own is called: what its client calls itself (up to 24 characters), without
/// a `-mcp-client`, `-client` or `-cli` at its end.
fn trimmed(client: &str) -> String {
    let ends = |tail: &str| client.len() > tail.len() && client.is_char_boundary(client.len() - tail.len()) && client[client.len() - tail.len()..].eq_ignore_ascii_case(tail);
    let cut = ["-mcp-client", "-client", "-cli"].iter().find(|tail| ends(tail)).map_or(client.len(), |tail| client.len() - tail.len());
    client[..cut].chars().take(24).collect()
}

/// Display name and colour (r, g, b) for an MCP client name (`clientInfo.name`), by itself: an agent of `FIXED`
/// has its own; another one the colour its name falls on (see `style_among`).
pub fn agent_style(client: &str) -> (String, (u8, u8, u8)) {
    style_among(client, &[])
}

/// The same among the agents of the sessions running (`clients`, what each one's client calls itself), so that two
/// agents running are told apart: each agent once, the named ones first in `FIXED`'s order, then the others by
/// name, takes its own colour (a named agent's, or the one another's name falls on) unless an agent before it took
/// it; then a named agent takes the first free colour of `OTHERS`, another agent the next free one after its own.
/// So Gemini and Antigravity, of one colour, differ when both run; an agent keeps its colour from day to day unless
/// it meets one of the same; the tray and the viewer give the same list the same colours. A client that gives no
/// name is one more agent ("Agent"), of the first colour of `OTHERS`. The tray and the viewer read the first 256
/// bytes of that name (`tray::read_small`: the file is in the mailbox, which a Sandbox's guest can write): two names
/// alike in those are one agent.
pub fn style_among(client: &str, clients: &[String]) -> (String, (u8, u8, u8)) {
    // The place in OTHERS another agent's name falls on (a client with no name: the first).
    let own = |s: &str| if s.is_empty() { 0 } else { s.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) as usize % OTHERS.len() };
    // Who an agent is, by the whole name its client gives as it gives it, in lower case (not as it is shown:
    // "open\0code" is not OpenCode, nor "acme\0-client" "acme-client"): a named one by its place in FIXED.
    let who = |raw: &str| {
        let c = raw.to_lowercase();
        FIXED.iter().position(|(is, _, _)| *is == c).ok_or(c)
    };
    let me = who(client);
    let client = shown_name(client);
    let mut running: Vec<Result<usize, String>> = clients.iter().map(|x| who(x)).collect();
    running.push(me.clone());
    running.sort(); // Ok (named) before Err (other); each by place or name
    running.dedup();
    let mut taken: Vec<(u8, u8, u8)> = Vec::new();
    let mut mine = (0, 0, 0);
    for agent in &running {
        let start = match agent {
            Ok(_) => 0,
            Err(name) => own(name),
        };
        let first = match agent {
            Ok(i) => FIXED[*i].2,
            Err(_) => OTHERS[start],
        };
        let colour = if taken.contains(&first) {
            (0..OTHERS.len()).map(|step| OTHERS[(start + step) % OTHERS.len()]).find(|c| !taken.contains(c)).unwrap_or(first)
        } else {
            first
        };
        taken.push(colour);
        if *agent == me {
            mine = colour;
        }
    }
    let name = match &me {
        Ok(i) => FIXED[*i].1.to_string(),
        Err(_) if client.trim().is_empty() => W::Agent.s().into(),
        Err(_) => trimmed(client.trim()),
    };
    (name, mine)
}

/// What a client calls itself (anything it chose) as it can be shown, in the window's header, the tray's menu
/// and its notices: line breaks and tabs as spaces, other control characters (a NUL would end a notice's title
/// there) and the marks that turn text around left out.
fn shown_name(client: &str) -> String {
    let turns = |c: char| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    client.chars().filter_map(|c| if c.is_whitespace() { Some(' ') } else if c.is_control() || turns(c) { None } else { Some(c) }).collect()
}

pub(crate) fn darker((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    ((r as f64 * 0.55) as u8, (g as f64 * 0.55) as u8, (b as f64 * 0.55) as u8)
}

/// The settings of Claude Code (`~/.claude.json`) name a doppeldesk MCP server, for every project or for one.
fn claude_registered(json: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return false };
    let named = |servers: Option<&serde_json::Value>| {
        servers.and_then(|s| s.as_object()).is_some_and(|s| s.iter().any(|(name, how)| is_doppel(name) || how.get("command").and_then(|c| c.as_str()).is_some_and(is_doppel)))
    };
    named(v.get("mcpServers")) || v.get("projects").and_then(|p| p.as_object()).is_some_and(|p| p.values().any(|project| named(project.get("mcpServers"))))
}

/// The settings of Codex (`~/.codex/config.toml`) have a table of an MCP server that names doppeldesk, in its
/// name or in what it runs.
fn codex_registered(toml: &str) -> bool {
    let mut server = false;
    toml.lines().map(|line| uncommented(line).trim()).any(|line| {
        if let Some(table) = line.strip_prefix('[') {
            server = names_server(table);
        }
        server && is_doppel(line)
    })
}

/// Whether a TOML table's name (what follows its `[`) is a key under `mcp_servers`: that key first, bare or
/// in quotes, then a dot. (`["mcp_servers.x"]` is one key with a dot in it, not a server's table.)
fn names_server(table: &str) -> bool {
    let name = table.trim_start();
    let rest = match name.chars().next() {
        Some(quote @ ('"' | '\u{27}')) => name[1..].strip_prefix("mcp_servers").and_then(|rest| rest.strip_prefix(quote)),
        _ => name.strip_prefix("mcp_servers"),
    };
    rest.is_some_and(|rest| rest.trim_start().starts_with('.'))
}

/// A line of TOML without its comment: what follows a `#` that is not in a string ("basic", where a
/// backslash keeps the character after it, or 'literal'). Strings of several lines are not known here.
fn uncommented(line: &str) -> &str {
    let (mut inside, mut kept) = (None, false);
    for (i, c) in line.char_indices() {
        match (inside, c) {
            _ if kept => kept = false,
            (Some('"'), '\\') => kept = true,
            (Some(quote), c) if c == quote => inside = None,
            (None, '"' | '\u{27}') => inside = Some(c),
            (None, '#') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn is_doppel(s: &str) -> bool {
    s.to_lowercase().contains("doppel")
}

/// The agents the empty screen lists, and whether each has doppeldesk registered: read from their settings,
/// of which nothing else is kept or shown.
pub(crate) fn known_agents() -> Vec<look::Known> {
    // Their settings are the person's own files, however big they have grown; past this they are not read.
    const SETTINGS_MAX: u64 = 64 << 20;
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let read = |file: &str| home.as_ref().and_then(|h| doppel_proto::read_capped(&h.join(file), SETTINGS_MAX).ok()).and_then(|raw| String::from_utf8(raw).ok());
    vec![
        look::Known { name: "Claude Code", colour: agent_style("claude-code").1, registered: read(".claude.json").is_some_and(|t| claude_registered(&t)) },
        look::Known { name: "Codex", colour: agent_style("codex-mcp-client").1, registered: read(".codex/config.toml").is_some_and(|t| codex_registered(&t)) },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_get_their_own_colour_and_name() {
        assert_eq!(agent_style("claude-code"), ("Claude Code".to_string(), (217, 119, 87)));
        assert_eq!(agent_style("codex-mcp-client").0, "Codex");
        assert_eq!(agent_style("codex-mcp-client").1, (127, 119, 221));
        assert_eq!(agent_style("").0, "에이전트");
        // What a client calls itself is not trusted: line breaks are spaces, other control characters (a NUL would
        // end a notice's title there) and the marks that turn text around are left out.
        assert_eq!(agent_style("Demo\u{0}Beta").0, "DemoBeta");
        assert_eq!(agent_style("Demo\nAgent\u{7}").0, "Demo Agent");
        assert_eq!(agent_style("abc\u{202e}fed\u{2066}").0, "abcfed");
        // All of Unicode's Bidi_Control: U+061C, U+200E-200F, U+202A-202E, U+2066-2069.
        let turns: String = ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'].iter().map(|c| format!("{c}x")).collect();
        assert_eq!(agent_style(&turns).0, "x".repeat(12));
        assert_eq!(agent_style("\u{0}\u{1b} ").0, "에이전트");
        let other = agent_style("my-agent");
        assert_eq!(other.0, "my-agent");
        assert_eq!(other, agent_style("my-agent"), "same name, same colour");
        // The names their clients were measured to give (2026-11-30).
        for (client, name) in [("antigravity-client", "Antigravity"), ("opencode", "OpenCode"), ("hermes-agent", "Hermes"), ("Cursor", "Cursor"), ("codex-mcp-client", "Codex")] {
            assert_eq!(agent_style(client).0, name, "{client}");
        }
        // Two names shown alike (a control character left out) are two agents, told apart.
        let alike = ["acme-client".to_string(), "acme\u{0}-client".to_string()];
        assert_eq!((style_among(&alike[0], &alike).0, style_among(&alike[1], &alike).0), ("acme".to_string(), "acme".to_string()));
        assert_ne!(style_among(&alike[0], &alike).1, style_among(&alike[1], &alike).1);
        // A name that is shown as OpenCode's (a control character left out) is not OpenCode.
        assert_eq!(agent_style("open\u{0}code").0, "opencode");
        assert_ne!(agent_style("open\u{0}code").1, agent_style("opencode").1);
        // A tool whose name only begins with OpenCode's is not OpenCode: both running are told apart.
        let both = ["opencode".to_string(), "opencode-helper-cli".to_string()];
        assert_eq!(style_among(&both[1], &both).0, "opencode-helper");
        assert_ne!(style_among(&both[0], &both), style_among(&both[1], &both));
        // Another agent's name without its client's tail; its colour is none of a named agent's.
        assert_eq!(agent_style("foo-mcp-client").0, "foo");
        assert_eq!(agent_style("Foo-CLI").0, "Foo");
        assert_eq!(agent_style("bar-client").0, "bar");
        assert_eq!(agent_style("-cli").0, "-cli", "nothing would be left");
        assert_eq!(agent_style("가-cli").0, "가");
        for name in ["foo", "bar", "baz", "qux", "my-agent"] {
            assert!(!FIXED.iter().any(|(_, _, c)| *c == agent_style(name).1), "{name}");
        }
    }

    #[test]
    fn agents_running_together_are_told_apart() {
        let all: Vec<String> = ["alpha", "beta", "gamma", "delta"].iter().map(|s| s.to_string()).collect();
        // Up to as many as there are colours: no two the same, whatever order they are given in.
        let colours: Vec<_> = all.iter().map(|n| style_among(n, &all).1).collect();
        for (i, c) in colours.iter().enumerate() {
            assert!(!colours[..i].contains(c), "{colours:?}");
        }
        let reversed: Vec<String> = all.iter().rev().cloned().collect();
        assert_eq!(all.iter().map(|n| style_among(n, &reversed).1).collect::<Vec<_>>(), colours, "the order given changes nothing");
        // Alone, or with named agents only, an agent has the colour its name falls on.
        let named = vec!["claude-code".to_string(), "codex-mcp-client".to_string()];
        assert_eq!(style_among("alpha", &named), agent_style("alpha"));
        assert_eq!(style_among("claude-code", &all), agent_style("claude-code"), "a named agent keeps its own");
        // The same agent twice is one agent.
        let twice = vec!["alpha".to_string(), "alpha".to_string(), "beta".to_string()];
        assert_ne!(style_among("alpha", &twice).1, style_among("beta", &twice).1);
        // Named agents of one colour (Antigravity has Gemini's): alone, each has it; together, the one first in
        // FIXED keeps it and the other takes the first free colour; two sessions of one agent are one agent.
        let (gemini, antigravity) = ("gemini-cli-mcp-client".to_string(), "antigravity-client".to_string());
        assert_eq!(agent_style(&gemini), ("Gemini".to_string(), (66, 133, 244)));
        assert_eq!(agent_style(&antigravity), ("Antigravity".to_string(), (66, 133, 244)));
        let both = vec![antigravity.clone(), gemini.clone(), antigravity.clone()];
        assert_eq!(style_among(&gemini, &both), ("Gemini".to_string(), (66, 133, 244)));
        assert_eq!(style_among(&antigravity, &both), ("Antigravity".to_string(), OTHERS[0]));
        // An other agent whose own colour a named agent took moves on too.
        let first = |n: &str| OTHERS.iter().position(|c| *c == agent_style(n).1).unwrap();
        let other = ["a", "b", "c", "d", "e", "f", "g", "h"].into_iter().find(|n| first(n) == 0).unwrap();
        let three = vec![gemini.clone(), antigravity.clone(), other.to_string()];
        let colours: Vec<_> = three.iter().map(|n| style_among(n, &three).1).collect();
        assert!(colours[0] != colours[1] && colours[1] != colours[2] && colours[0] != colours[2], "{colours:?}");
        // A client that gives no name is an agent too: one whose name falls on its colour moves on.
        let nameless = vec![String::new(), other.to_string()];
        assert_eq!(style_among("", &nameless), (W::Agent.s().to_string(), OTHERS[0]));
        assert_ne!(style_among(other, &nameless).1, OTHERS[0]);
        // Cursor is matched by its whole name: another tool with "cursor" in its name is another agent.
        assert_eq!(agent_style("cursor-tools-cli").0, "cursor-tools");
        assert_ne!(style_among("cursor-tools-cli", &["Cursor".to_string()]).1, agent_style("Cursor").1);
    }

    #[test]
    fn agents_are_registered_when_their_settings_name_doppeldesk() {
        // Claude Code: for every project, or for one; by the server's name or by what it runs.
        assert!(claude_registered(r#"{"mcpServers":{"doppeldesk":{"command":"x.exe","args":["mcp"]}}}"#));
        assert!(claude_registered(r#"{"mcpServers":{"desk":{"command":"C:\\Programs\\doppeldesk\\doppel.exe"}}}"#));
        assert!(claude_registered(r#"{"projects":{"C:/a":{"mcpServers":{}},"C:/b":{"mcpServers":{"Doppeldesk":{}}}}}"#));
        assert!(!claude_registered(r#"{"mcpServers":{"other":{"command":"other.exe"}},"note":"doppeldesk"}"#));
        assert!(!claude_registered("{}") && !claude_registered("not json") && !claude_registered(r#"{"mcpServers":7}"#));
        // Codex: a table of an MCP server, by its name or by a line in it.
        assert!(codex_registered("model = \"x\"\n[mcp_servers.doppeldesk]\ncommand = \"doppel.exe\"\n"));
        assert!(codex_registered("[mcp_servers.desk]\nargs = [\"mcp\"]\ncommand = 'C:\\p\\doppel.exe'\n[other]\n"));
        assert!(!codex_registered("# doppeldesk\nnote = \"doppeldesk\"\n[mcp_servers.other]\ncommand = \"o.exe\"\n[notes]\nx = \"doppel\"\n"));
        assert!(!codex_registered("[mcp_servers.other]\n# command = \"doppel.exe\"\n") && !codex_registered(""));
        // A comment after a value is not what the table says; a table's name may be in quotes.
        assert!(!codex_registered("[mcp_servers.other]\ncommand = \"other.exe\" # replaces doppeldesk\n"));
        assert!(codex_registered("[\"mcp_servers\".doppeldesk]\ncommand = \"d.exe\"\n"));
        assert!(codex_registered("[ mcp_servers . 'desk' ] # one\ncommand = \"C:\\\\p\\\\doppel.exe\" # two\n"));
        assert!(!codex_registered("[\"not mcp_servers\".doppeldesk]\ncommand = \"doppel.exe\"\n"));
        // One key with a dot in it is not a table under mcp_servers; nor is a longer name, or an array of tables.
        assert!(!codex_registered("[\"mcp_servers.doppeldesk\"]\ncommand = \"other.exe\"\n"));
        assert!(!codex_registered("[mcp_servers_old.doppeldesk]\nx = 1\n") && !codex_registered("[[mcp_servers.doppeldesk]]\nx = 1\n"));
        assert!(names_server("'mcp_servers' . desk]") && names_server("mcp_servers.a.env]") && !names_server("mcp_servers]"));
        assert_eq!(uncommented("a = 'x # y' # z"), "a = 'x # y' ");
        assert_eq!(uncommented("a = \"q\\\" # r\" # s"), "a = \"q\\\" # r\" ");
        assert_eq!((uncommented("# all"), uncommented("no = 1")), ("", "no = 1"));
    }
}
