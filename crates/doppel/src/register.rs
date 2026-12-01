//! `doppel register`: the commands that register this exe, where it is now, as the MCP server `doppeldesk` with
//! Claude Code (for the user) or Codex, for the person to run in PowerShell. An agent names the exe by its full
//! path: after the exe is moved, they are run again. Nothing is run here: a registration made before may carry
//! settings of the person's (`-e DOPPEL_BACKEND=hidden`) that a new one made for them would drop, and an agent's
//! program found beside this exe is not one to run.

use std::path::Path;

/// For `agent` ("claude" or "codex"): the registration made before taken away (it may not be there), then this exe
/// (`exe`) added.
fn commands(agent: &str, exe: &Path) -> [String; 2] {
    let exe = word(&exe.display().to_string());
    match agent {
        "claude" => ["claude mcp remove -s user doppeldesk".into(), format!("claude mcp add -s user doppeldesk -- {exe} mcp")],
        _ => ["codex mcp remove doppeldesk".into(), format!("codex mcp add doppeldesk -- {exe} mcp")],
    }
}

/// A word as PowerShell reads it back as it is: one with anything but letters, digits and `_ . : \ / -` in it
/// (a space, `&`, `;`, `$`, a quote...) in single quotes, each single quote in it doubled: PowerShell takes the
/// curly ones (U+2018 to U+201B) for one too (about_Quoting_Rules).
fn word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "_.:\\/-".contains(c)) {
        return w.to_string();
    }
    let mut quoted = String::from("'");
    for c in w.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted + "'"
}

pub fn run(args: &[String]) -> Result<(), String> {
    if let Some(a) = args.first() {
        return Err(format!("takes no options ({a:?}); it prints the commands to run"));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    println!("To register this doppel.exe, where it is now, with your agent, run in PowerShell:");
    for (agent, name) in [("claude", "Claude Code"), ("codex", "Codex")] {
        let [remove, add] = commands(agent, &exe);
        println!("\n  {name}:\n    {remove}\n    {add}");
    }
    println!(
        "\nThe first takes away a registration made before (from where the exe was); it says so when there is none.\n\
         Give the second any settings that registration had again (Claude Code: -e NAME=value, Codex: --env NAME=value).\n\
         Registered with Claude Code for one project (without -s user)? That one comes first there: remove it in that\n\
         project's folder too (claude mcp remove -s local doppeldesk)."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_agent_is_told_this_exe_where_it_is_as_powershell_reads_it() {
        let [remove, add] = commands("claude", Path::new(r"C:\Users\a b\Downloads\doppel.exe"));
        assert_eq!(remove, "claude mcp remove -s user doppeldesk");
        assert_eq!(add, r"claude mcp add -s user doppeldesk -- 'C:\Users\a b\Downloads\doppel.exe' mcp");
        assert_eq!(commands("codex", Path::new(r"C:\x\doppel.exe")), ["codex mcp remove doppeldesk".to_string(), r"codex mcp add doppeldesk -- C:\x\doppel.exe mcp".into()]);
        // What PowerShell would read otherwise: & ; $ ` ( ) and a quote.
        assert_eq!(word(r"C:\R&D\doppel.exe"), r"'C:\R&D\doppel.exe'");
        assert_eq!(word(r"C:\O'Brien\$x;`(y)\doppel.exe"), r"'C:\O''Brien\$x;`(y)\doppel.exe'");
        assert_eq!(word(""), "''");
        assert_eq!(word("C:\\O\u{2019}Brien\\doppel.exe"), "'C:\\O\u{2019}\u{2019}Brien\\doppel.exe'", "a curly quote is one too");
    }

    #[test]
    fn no_options() {
        assert!(run(&["--claude".into()]).unwrap_err().contains("takes no options"));
    }
}
