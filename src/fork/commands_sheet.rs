//! FORK(cheatsheet): the short action sheet agents read to drive the window
//! (Linear CAM-3026). `scripts/docs.ts` generates `defaults/COMMANDS.md` from
//! the command table; `mods::write_workspace` writes it beside AGENTS.md, so an
//! agent doing everyday tab, pane, space and terminal control need not read
//! the long guide.

pub const COMMANDS_MD: &str = include_str!("../../defaults/COMMANDS.md");

#[cfg(test)]
mod tests {
    use super::COMMANDS_MD;
    use crate::commands::COMMANDS;

    #[test]
    fn the_sheet_has_a_line_for_every_command() {
        let lines: std::collections::HashSet<&str> =
            COMMANDS_MD.lines().filter_map(|l| l.split(' ').next()).collect();
        let missing: Vec<&str> = COMMANDS.iter().map(|c| c.name).filter(|n| !lines.contains(n)).collect();
        assert!(missing.is_empty(), "defaults/COMMANDS.md lacks: {missing:?}; run just docs-generate");
    }

    #[test]
    fn the_sheet_stays_short() {
        // Same cap as SHEET_CAP in scripts/docs.ts; change both.
        // A Windows checkout adds a byte to every line.
        let bytes = COMMANDS_MD.replace("\r\n", "\n").len();
        assert!(bytes <= 8192, "defaults/COMMANDS.md is {bytes} bytes");
    }
}
