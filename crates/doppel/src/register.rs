//! `doppel register [--claude] [--codex]`: registers this exe, where it is now, as the MCP server `doppeldesk` with
//! Claude Code (for the user) or Codex, through their own commands. An agent names the exe by its full path: after
//! the exe is moved, this is run again. With neither switch it only says the commands.

use std::path::Path;
use std::process::Command;

/// What is run for `agent` ("claude" or "codex"): the registration made before taken away (it may not be there),
/// then this exe (`exe`) added.
fn commands(agent: &str, exe: &Path) -> [Vec<String>; 2] {
    let exe = exe.display().to_string();
    let to = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match agent {
        "claude" => [to(&["mcp", "remove", "-s", "user", "doppeldesk"]), to(&["mcp", "add", "-s", "user", "doppeldesk", "--", &exe, "mcp"])],
        _ => [to(&["mcp", "remove", "doppeldesk"]), to(&["mcp", "add", "doppeldesk", "--", &exe, "mcp"])],
    }
}

/// A command as the person would type it: a word with a space or a quote in it in quotes.
fn shown(agent: &str, args: &[String]) -> String {
    let word = |w: &str| if w.is_empty() || w.contains([' ', '"', '\t']) { format!("\"{}\"", w.replace('"', "\\\"")) } else { w.to_string() };
    std::iter::once(agent).chain(args.iter().map(String::as_str)).map(word).collect::<Vec<_>>().join(" ")
}

/// The agent's program: `agent` (an .exe on PATH), else `agent.cmd` (an npm install). None when neither runs.
fn program(agent: &str, args: &[String]) -> Option<std::io::Result<std::process::Output>> {
    for name in [agent.to_string(), format!("{agent}.cmd")] {
        match Command::new(&name).args(args).output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            done => return Some(done),
        }
    }
    None
}

pub fn run(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut agents = Vec::new();
    for a in args {
        match a.as_str() {
            "--claude" => agents.push("claude"),
            "--codex" => agents.push("codex"),
            other => return Err(format!("unknown option {other:?}; use --claude and/or --codex")),
        }
    }
    if agents.is_empty() {
        println!("Register this doppel.exe, where it is now, with your agent (again after moving it):");
        for agent in ["claude", "codex"] {
            println!("  {}", shown(agent, &commands(agent, &exe)[1]));
        }
        println!("or run: doppel register --claude (and/or --codex)");
        return Ok(());
    }
    let mut failed = Vec::new();
    for agent in agents {
        let [remove, add] = commands(agent, &exe);
        if program(agent, &remove).is_none() {
            failed.push(format!("{agent} was not found on PATH; register with: {}", shown(agent, &add)));
            continue;
        }
        match program(agent, &add) {
            Some(Ok(out)) if out.status.success() => println!("registered with {agent}: {}", exe.display()),
            Some(Ok(out)) => failed.push(format!(
                "{} failed ({}): {}",
                shown(agent, &add),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Some(Err(e)) => failed.push(format!("{}: {e}", shown(agent, &add))),
            None => failed.push(format!("{agent} was not found on PATH; register with: {}", shown(agent, &add))),
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_agent_is_told_this_exe_where_it_is() {
        let exe = Path::new(r"C:\Users\a b\Downloads\doppel.exe");
        let [remove, add] = commands("claude", exe);
        assert_eq!(shown("claude", &remove), "claude mcp remove -s user doppeldesk");
        assert_eq!(shown("claude", &add), r#"claude mcp add -s user doppeldesk -- "C:\Users\a b\Downloads\doppel.exe" mcp"#);
        let [remove, add] = commands("codex", exe);
        assert_eq!(shown("codex", &remove), "codex mcp remove doppeldesk");
        assert_eq!(shown("codex", &add), r#"codex mcp add doppeldesk -- "C:\Users\a b\Downloads\doppel.exe" mcp"#);
        // A path without a space is shown as it is, one with a quote quoted.
        assert_eq!(shown("codex", &commands("codex", Path::new(r"C:\x\doppel.exe"))[1]), r"codex mcp add doppeldesk -- C:\x\doppel.exe mcp");
        assert_eq!(shown("x", &["a\"b".into(), String::new()]), r#"x "a\"b" """#);
    }

    #[test]
    fn only_the_two_switches() {
        assert!(run(&["--claud".into()]).unwrap_err().contains("unknown option"));
    }
}
