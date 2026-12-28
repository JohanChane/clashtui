//! Windows UTF-16 command-line (MSVC CRT / `CommandLineToArgvW`) and environment block encoders.
//!
//! Kept free of Win32 syscalls so every quoting and environment rule is unit-tested on all hosts.

use anyhow::{Result, bail, ensure};
use std::path::{Path, PathBuf};

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
const NEWLINE: u16 = b'\n' as u16;
const VTAB: u16 = 0x0b;
const EQUALS: u16 = b'=' as u16;

pub fn ensure_no_nul(units: &[u16], what: &str) -> Result<()> {
    ensure!(
        !units.contains(&0),
        "{what} cannot contain an interior NUL character"
    );
    Ok(())
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Probe a candidate executable path for direct `CreateProcessW` execution.
///
/// When `base` has no extension, only native PE/DOS extensions (`exe` and `com`) are considered
/// (honoring their relative priority in `pathext` when listed). Batch shims (`.bat`/`.cmd`, which
/// `CreateProcessW` implicitly wraps in `cmd.exe /c` without `cmd.exe` metacharacter escaping) and
/// non-PE script extensions (`.vbs`, `.js`, `.msc`, `.ps1`, etc., which fail with
/// `ERROR_BAD_EXE_FORMAT`) are intentionally ignored.
pub fn probe_pe_candidate(base: &Path, pathext: Option<&str>) -> Option<PathBuf> {
    if base.extension().is_some() {
        return is_executable_file(base).then(|| base.to_path_buf());
    }

    let mut order: [&str; 2] = ["exe", "com"];
    if let Some(pathext) = pathext {
        for token in pathext.split(';') {
            let ext = token.trim().trim_start_matches('.');
            if ext.eq_ignore_ascii_case("com") {
                order = ["com", "exe"];
                break;
            }
            if ext.eq_ignore_ascii_case("exe") {
                order = ["exe", "com"];
                break;
            }
        }
    }

    for ext in order {
        let with_ext = base.with_extension(ext);
        if is_executable_file(&with_ext) {
            return Some(with_ext);
        }
    }
    is_executable_file(base).then(|| base.to_path_buf())
}

/// Encode `program` (`argv[0]`) and `args` (`argv[1..]`) into a NUL-terminated UTF-16 command
/// line following Windows `CommandLineToArgvW` / MSVC CRT rules.
pub fn encode_command_line<I, S>(program: &[u16], args: I) -> Result<Vec<u16>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<[u16]>,
{
    ensure!(!program.is_empty(), "Program path cannot be empty");
    ensure_no_nul(program, "Program path")?;
    ensure!(
        !program.contains(&QUOTE),
        "Program path cannot contain '\"'"
    );

    let mut cmd = Vec::with_capacity(program.len() + 32);
    // Always quote argv[0]: in Windows CRT/CommandLineToArgvW, backslashes inside a quoted
    // argv[0] are literal and the next '"' unconditionally terminates argv[0].
    cmd.push(QUOTE);
    cmd.extend_from_slice(program);
    cmd.push(QUOTE);

    for arg in args {
        let arg = arg.as_ref();
        ensure_no_nul(arg, "Command argument")?;
        cmd.push(SPACE);
        append_crt_arg(&mut cmd, arg);
    }

    cmd.push(0);
    Ok(cmd)
}

fn needs_quotes(arg: &[u16]) -> bool {
    arg.is_empty()
        || arg
            .iter()
            .any(|&c| matches!(c, SPACE | TAB | NEWLINE | VTAB | QUOTE))
}

fn append_crt_arg(cmd: &mut Vec<u16>, arg: &[u16]) {
    if !needs_quotes(arg) {
        cmd.extend_from_slice(arg);
        return;
    }

    cmd.push(QUOTE);
    let mut backslashes = 0usize;
    for &c in arg {
        if c == BACKSLASH {
            backslashes += 1;
        } else if c == QUOTE {
            cmd.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2 + 1));
            cmd.push(QUOTE);
            backslashes = 0;
        } else {
            cmd.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            backslashes = 0;
            cmd.push(c);
        }
    }
    cmd.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2));
    cmd.push(QUOTE);
}

fn fold_env_unit(u: u16) -> u16 {
    if (b'a' as u16..=b'z' as u16).contains(&u) {
        u - 32
    } else if let Some(ch) = char::from_u32(u32::from(u)) {
        let mut buf = [0u16; 2];
        let upper = ch.to_uppercase().next().unwrap_or(ch);
        if upper.len_utf16() == 1 {
            upper.encode_utf16(&mut buf)[0]
        } else {
            u
        }
    } else {
        u
    }
}

fn cmp_env_key_ci(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    a.iter()
        .copied()
        .map(fold_env_unit)
        .cmp(b.iter().copied().map(fold_env_unit))
}

/// Build a sorted, double-NUL-terminated UTF-16 environment block (`CREATE_UNICODE_ENVIRONMENT`).
///
/// `overrides` replace `inherited` entries case-insensitively while preserving the override's
/// key casing. Inherited hidden drive variables such as `=C:=C:\dir` are retained; explicit
/// `overrides` keys must be non-empty and must not contain `'='` or NUL.
pub fn encode_env_block(
    inherited: impl IntoIterator<Item = (Vec<u16>, Vec<u16>)>,
    overrides: impl IntoIterator<Item = (Vec<u16>, Vec<u16>)>,
) -> Result<Vec<u16>> {
    let mut entries: Vec<(Vec<u16>, Vec<u16>)> = Vec::new();

    for (key, val) in inherited {
        if key.is_empty() || key.contains(&0) || val.contains(&0) {
            continue;
        }
        // Hidden per-drive entries start with '=' (e.g. "=C:"), so '=' is only forbidden after 0.
        if key[1..].contains(&EQUALS) {
            continue;
        }
        upsert_env(&mut entries, key, val);
    }

    for (key, val) in overrides {
        if key.is_empty() {
            bail!("Environment variable name cannot be empty");
        }
        ensure_no_nul(&key, "Environment variable name")?;
        ensure_no_nul(&val, "Environment variable value")?;
        ensure!(
            !key.contains(&EQUALS),
            "Environment variable name cannot contain '='"
        );
        upsert_env(&mut entries, key, val);
    }

    entries.sort_by(|(ka, _), (kb, _)| cmp_env_key_ci(ka, kb));

    let total_units: usize = entries
        .iter()
        .map(|(k, v)| k.len() + 1 + v.len() + 1)
        .sum::<usize>()
        + 1;
    let mut block = Vec::with_capacity(total_units.max(2));
    for (key, val) in entries {
        block.extend_from_slice(&key);
        block.push(EQUALS);
        block.extend_from_slice(&val);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn upsert_env(entries: &mut Vec<(Vec<u16>, Vec<u16>)>, key: Vec<u16>, val: Vec<u16>) {
    if let Some(slot) = entries
        .iter_mut()
        .find(|(existing, _)| cmp_env_key_ci(existing, &key) == std::cmp::Ordering::Equal)
    {
        *slot = (key, val);
    } else {
        entries.push((key, val));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// Reference implementation of Win32 `CommandLineToArgvW` / MSVC CRT argv parsing.
    fn parse_windows_cmdline(cmdline: &[u16]) -> Vec<Vec<u16>> {
        let end = cmdline
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(cmdline.len());
        let s = &cmdline[..end];
        let mut args = Vec::new();
        let mut i = 0;

        // Parse argv[0]
        let mut argv0 = Vec::new();
        if s.first() == Some(&QUOTE) {
            i += 1;
            while i < s.len() && s[i] != QUOTE {
                argv0.push(s[i]);
                i += 1;
            }
            if i < s.len() && s[i] == QUOTE {
                i += 1;
            }
        } else {
            while i < s.len() && s[i] != SPACE && s[i] != TAB {
                argv0.push(s[i]);
                i += 1;
            }
        }
        args.push(argv0);

        // Parse argv[1..]
        loop {
            while i < s.len() && (s[i] == SPACE || s[i] == TAB) {
                i += 1;
            }
            if i >= s.len() {
                break;
            }
            let mut current = Vec::new();
            let mut in_quotes = false;
            while i < s.len() {
                let mut backslashes = 0usize;
                while i < s.len() && s[i] == BACKSLASH {
                    backslashes += 1;
                    i += 1;
                }
                if i < s.len() && s[i] == QUOTE {
                    current.extend(std::iter::repeat_n(BACKSLASH, backslashes / 2));
                    if backslashes.is_multiple_of(2) {
                        if in_quotes && i + 1 < s.len() && s[i + 1] == QUOTE {
                            current.push(QUOTE);
                            i += 1;
                        } else {
                            in_quotes = !in_quotes;
                        }
                    } else {
                        current.push(QUOTE);
                    }
                    i += 1;
                } else {
                    current.extend(std::iter::repeat_n(BACKSLASH, backslashes));
                    if i >= s.len() || (!in_quotes && (s[i] == SPACE || s[i] == TAB)) {
                        break;
                    }
                    current.push(s[i]);
                    i += 1;
                }
            }
            args.push(current);
        }
        args
    }

    #[test]
    fn command_line_roundtrips_spaces_quotes_trailing_backslashes_and_surrogates() {
        let program = utf16(r"C:\Program Files\Clash TUI\powershell.exe");
        let tricky_str_cases = [
            "",
            "plain",
            "with spaces",
            "with\ttab",
            "with\nnewline",
            "with\x0bvertical-tab",
            r#"quote"in"middle"#,
            r#""surrounded by quotes""#,
            r"C:\trailing\backslash\",
            r"C:\Program Files\trailing backslash\",
            r"C:\Program Files\multiple trailing\\\",
            r#"backslash\"before"quote"#,
            r#"even\\"backslashes"before quote"#,
            r#"odd\\\"backslashes and spaces"#,
            r"\\",
            r#"\"#,
            r#"""#,
            r#""""#,
            "中文路径 C:\\用户\\配置 文件夹\\",
            "[Console]::Out.Write('hello \"world\" \\\\')",
        ];

        let mut args: Vec<Vec<u16>> = tricky_str_cases.iter().map(|s| utf16(s)).collect();
        // Include an unpaired UTF-16 high surrogate to verify non-UTF-8 OsString fidelity.
        args.push(vec![b'a' as u16, 0xD800, SPACE, BACKSLASH, QUOTE, 0xDC00]);

        let encoded = encode_command_line(&program, &args).unwrap();
        assert_eq!(*encoded.last().unwrap(), 0);
        assert!(!encoded[..encoded.len() - 1].contains(&0));

        let parsed = parse_windows_cmdline(&encoded);
        assert_eq!(parsed[0], program);
        assert_eq!(&parsed[1..], args.as_slice());
    }

    #[test]
    fn command_line_rejects_empty_quote_in_program_and_interior_nul() {
        assert!(encode_command_line(&[], std::iter::empty::<&[u16]>()).is_err());
        assert!(
            encode_command_line(&utf16("bad\"prog.exe"), std::iter::empty::<&[u16]>()).is_err()
        );
        assert!(encode_command_line(&[b'a' as u16, 0], std::iter::empty::<&[u16]>()).is_err());
        assert!(encode_command_line(&utf16("ok.exe"), [&[b'x' as u16, 0][..]]).is_err());
    }

    #[test]
    fn env_block_sorts_case_insensitively_overrides_path_and_retains_drive_vars() {
        let inherited = vec![
            (utf16("=C:"), utf16(r"C:\Users\johan")),
            (utf16("SystemRoot"), utf16(r"C:\Windows")),
            (utf16("Path"), utf16(r"C:\OldPath")),
            (utf16("z_last"), utf16("1")),
        ];
        let overrides = vec![
            (utf16("PATH"), utf16(r"C:\NewPath;C:\Tools")),
            (utf16("CLASHTUI_PROCESS_JOB"), utf16(r"Local\Job-1")),
        ];

        let block = encode_env_block(inherited, overrides).unwrap();
        assert!(block.ends_with(&[0, 0]));

        let decoded: Vec<String> = block[..block.len() - 1]
            .split(|&u| u == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf16(s).unwrap())
            .collect();

        assert_eq!(
            decoded,
            vec![
                r"=C:=C:\Users\johan",
                r"CLASHTUI_PROCESS_JOB=Local\Job-1",
                r"PATH=C:\NewPath;C:\Tools",
                r"SystemRoot=C:\Windows",
                "z_last=1",
            ]
        );

        // Reject invalid override keys and interior NULs.
        assert!(encode_env_block([], [(Vec::new(), utf16("v"))]).is_err());
        assert!(encode_env_block([], [(utf16("BAD=KEY"), utf16("v"))]).is_err());
        assert!(encode_env_block([], [(vec![b'A' as u16, 0], utf16("v"))]).is_err());
        assert!(encode_env_block([], [(utf16("A"), vec![b'v' as u16, 0])]).is_err());
    }

    #[test]
    fn probe_pe_candidate_ignores_batch_and_script_shims_in_pathext() {
        let dir = crate::test_support::TempDir::new("clashtui-win-probe");
        let pathext = Some(".BAT;.CMD;.VBS;.JS;.PS1;.COM;.EXE");

        for shim in ["code.cmd", "code.bat", "code.vbs", "code.ps1"] {
            std::fs::write(dir.join(shim), b"shim").unwrap();
        }
        // Must not resolve bare "code" to .cmd/.bat/.vbs/.ps1 even when listed earlier in PATHEXT.
        assert_eq!(probe_pe_candidate(&dir.join("code"), pathext), None);

        // Explicit extension is still checked verbatim.
        assert_eq!(
            probe_pe_candidate(&dir.join("code.cmd"), pathext),
            Some(dir.join("code.cmd"))
        );

        // Once native .exe/.com exist, respects relative .COM vs .EXE priority from PATHEXT.
        std::fs::write(dir.join("tool.exe"), b"pe").unwrap();
        std::fs::write(dir.join("tool.com"), b"pe").unwrap();
        assert_eq!(
            probe_pe_candidate(&dir.join("tool"), Some(".COM;.EXE;.BAT;.CMD")),
            Some(dir.join("tool.com"))
        );
        assert_eq!(
            probe_pe_candidate(&dir.join("tool"), Some(".EXE;.COM;.BAT;.CMD")),
            Some(dir.join("tool.exe"))
        );
        assert_eq!(
            probe_pe_candidate(&dir.join("tool"), None),
            Some(dir.join("tool.exe"))
        );
    }
}
