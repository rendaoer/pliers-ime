//! `pliers completions <bash|zsh|fish|nu>`：通过 `clap_complete` / `clap_complete_nushell` 自动生成补全脚本。

use clap::CommandFactory;
use clap_complete::{Shell, generate};
use clap_complete_nushell::Nushell;

use crate::cli::{Cli, CompletionsArgs, ShellArg};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &CompletionsArgs) -> Result<()> {
    let script = generate_script(args.shell);
    print!("{script}");
    Ok(())
}

pub fn generate_script(shell: ShellArg) -> String {
    let mut cmd = Cli::command();
    let mut buf = Vec::new();
    match shell {
        ShellArg::Bash => generate(Shell::Bash, &mut cmd, "pliers", &mut buf),
        ShellArg::Zsh => generate(Shell::Zsh, &mut cmd, "pliers", &mut buf),
        ShellArg::Fish => generate(Shell::Fish, &mut cmd, "pliers", &mut buf),
        ShellArg::Nu => generate(Nushell, &mut cmd, "pliers", &mut buf),
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 四个_shell_补全均能自动生成且包含核心子命令() {
        for sh in [ShellArg::Bash, ShellArg::Zsh, ShellArg::Fish, ShellArg::Nu] {
            let script = generate_script(sh);
            for sub in [
                "lookup", "doctor", "config", "init", "skin", "scheme", "dict", "user",
            ] {
                assert!(script.contains(sub), "{sh:?} 缺少子命令 {sub}");
            }
        }
    }
}
