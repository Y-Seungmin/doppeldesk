//! An agent as the viewer and the tray show it: its name and colour from what its MCP client calls itself, and
//! whether Claude Code and Codex have doppeldesk registered (the empty screen's list).

use std::path::PathBuf;

use crate::text::W;
use crate::watch_look as look;

/// Display name and colour (r, g, b) for an MCP client name (`clientInfo.name`).
pub fn agent_style(client: &str) -> (String, (u8, u8, u8)) {
    let client = &shown_name(client);
    let c = client.trim().to_lowercase();
    if c.contains("claude-code") || c == "claude code" {
        ("Claude Code".into(), (217, 119, 87))
    } else if c.contains("claude") {
        ("Claude".into(), (217, 119, 87))
    } else if c.contains("codex") {
        ("Codex".into(), (127, 119, 221))
    } else if c.contains("gemini") {
        ("Gemini".into(), (66, 133, 244))
    } else if c.is_empty() {
        (W::Agent.s().into(), (29, 158, 117))
    } else {
        const OTHERS: [(u8, u8, u8); 4] = [(29, 158, 117), (212, 83, 126), (186, 117, 23), (55, 138, 221)];
        let h = c.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        (client.trim().chars().take(24).collect(), OTHERS[h as usize % OTHERS.len()])
    }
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
        look::Known { name: "Codex", colour: agent_style("codex").1, registered: read(".codex/config.toml").is_some_and(|t| codex_registered(&t)) },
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
