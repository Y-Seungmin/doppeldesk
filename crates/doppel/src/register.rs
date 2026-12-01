//! `doppel register`: the commands that register this exe, where it is now, as the MCP server `doppeldesk` with
//! Claude Code (for the user), for the person to run in PowerShell. An agent names the exe by its full path: after
//! the exe is moved, they are run again. Nothing is run here: a registration made before may carry settings of the
//! person's (`-e DOPPEL_BACKEND=hidden`) that a new one made for them would drop, and an agent's program found beside
//! this exe is not one to run. Codex's command is in the README, not printed: an npm-installed codex is a .cmd, which
//! cmd.exe reads again, so no quoting printed here would hold for it.

use std::path::Path;

/// The registration made before taken away (it may not be there), then this exe (`exe`) added.
fn commands(exe: &Path) -> [String; 2] {
    let exe = word(&exe.display().to_string());
    ["claude mcp remove -s user doppeldesk".into(), format!("claude mcp add -s user doppeldesk -- {exe} mcp")]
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
    let [remove, add] = commands(&exe);
    println!("To register this doppel.exe, where it is now, with Claude Code, run in PowerShell:\n\n    {remove}\n    {add}");
    println!(
        "\nThe first takes away a registration made before (from where the exe was); it says so when there is none.\n\
         Give the second any settings that registration had again (-e NAME=value).\n\
         Registered for one project (without -s user)? That one comes first there: remove it in that project's folder\n\
         too (claude mcp remove -s local doppeldesk). For Codex, see the README."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_is_told_this_exe_where_it_is_as_powershell_reads_it() {
        let [remove, add] = commands(Path::new(r"C:\Users\a b\Downloads\doppel.exe"));
        assert_eq!(remove, "claude mcp remove -s user doppeldesk");
        assert_eq!(add, r"claude mcp add -s user doppeldesk -- 'C:\Users\a b\Downloads\doppel.exe' mcp");
        assert_eq!(commands(Path::new(r"C:\x\doppel.exe"))[1], r"claude mcp add -s user doppeldesk -- C:\x\doppel.exe mcp");
        // What PowerShell would read otherwise: & ; $ ` ( ) and a quote.
        assert_eq!(word(r"C:\R&D\doppel.exe"), r"'C:\R&D\doppel.exe'");
        assert_eq!(word(r"C:\O'Brien\$x;`(y)\doppel.exe"), r"'C:\O''Brien\$x;`(y)\doppel.exe'");
        assert_eq!(word(""), "''");
        assert_eq!(word("C:\\O\u{2019}Brien\\doppel.exe"), "'C:\\O\u{2019}\u{2019}Brien\\doppel.exe'", "a curly quote is one too");
    }

    #[test]
    fn no_options() {
        assert!(run(&["--codex".into()]).unwrap_err().contains("takes no options"));
    }
}
