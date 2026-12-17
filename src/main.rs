use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const ORIGINAL: &[u8; 10] = b"ineligible";
const PATCHED: &[u8; 10] = b"inexigible";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const ORIGIN_NOTICE: &str = "Based on AI Unlocker. Copyright (c) 2026 Brent (t.me/nova_txt). Origin: https://github.com/confeden/Antigravity. Source-Available Restricted Use License; see LICENSE.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Patch,
    Restore,
    Status,
}

#[derive(Debug, Eq, PartialEq)]
struct Change {
    replacements: usize,
    already_in_state: bool,
}

fn usage() {
    println!(
        "Antigravity Patch {VERSION}\n\n\
         Использование:\n\
           antigravity-patch patch [ПУТЬ]\n\
           antigravity-patch status [ПУТЬ]\n\
           antigravity-patch restore [ПУТЬ]\n\n\
         ПУТЬ — папка установки Antigravity или файл language_server.exe/agy.exe.\n\
         Без ПУТЬ проверяются стандартные папки установки.\n\
         Перед patch и restore полностью закройте Antigravity."
    );
}

fn replace_all(data: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    assert_eq!(from.len(), to.len());
    assert!(!from.is_empty());
    if data.len() < from.len() {
        return 0;
    }
    let mut replacements = 0;
    let mut offset = 0;
    while offset + from.len() <= data.len() {
        if &data[offset..offset + from.len()] == from {
            data[offset..offset + to.len()].copy_from_slice(to);
            replacements += 1;
            offset += from.len();
        } else {
            offset += 1;
        }
    }
    replacements
}

fn count_occurrences(data: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || data.len() < needle.len() {
        return 0;
    }
    (0..=data.len() - needle.len())
        .filter(|&offset| &data[offset..offset + needle.len()] == needle)
        .count()
}

fn temporary_path(target: &Path) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    target.with_file_name(format!(
        ".{name}.{}.{}.agpatch",
        std::process::id(),
        nonce
    ))
}

fn atomic_write(target: &Path, data: &[u8]) -> Result<(), String> {
    let temporary = temporary_path(target);
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| format!("не удалось создать временный файл: {error}"))?;
        file.write_all(data)
            .and_then(|_| file.sync_all())
            .map_err(|error| format!("не удалось записать временный файл: {error}"))?;
        drop(file);
        let permissions = fs::metadata(target)
            .map_err(|error| format!("не удалось прочитать атрибуты файла: {error}"))?
            .permissions();
        fs::set_permissions(&temporary, permissions)
            .map_err(|error| format!("не удалось сохранить атрибуты файла: {error}"))?;
        fs::rename(&temporary, target).map_err(|error| {
            format!(
                "не удалось заменить {}: {error}. Полностью закройте Antigravity и повторите команду",
                target.display()
            )
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn change_file(path: &Path, from: &[u8], to: &[u8]) -> Result<Change, String> {
    let mut data = fs::read(path)
        .map_err(|error| format!("{}: не удалось прочитать файл: {error}", path.display()))?;
    let replacements = replace_all(&mut data, from, to);
    if replacements > 0 {
        atomic_write(path, &data)?;
        return Ok(Change {
            replacements,
            already_in_state: false,
        });
    }
    if count_occurrences(&data, to) > 0 {
        return Ok(Change {
            replacements: 0,
            already_in_state: true,
        });
    }
    Err(format!(
        "{}: сигнатура не найдена; эта версия Antigravity не поддерживается, файл не изменён",
        path.display()
    ))
}

fn status_file(path: &Path) -> Result<String, String> {
    let data = fs::read(path)
        .map_err(|error| format!("{}: не удалось прочитать файл: {error}", path.display()))?;
    let original = count_occurrences(&data, ORIGINAL);
    let patched = count_occurrences(&data, PATCHED);
    match (original, patched) {
        (0, 0) => Err(format!(
            "{}: сигнатуры не найдены; версия не поддерживается",
            path.display()
        )),
        (_, 0) => Ok(format!("не пропатчен (сигнатур: {original})")),
        (0, _) => Ok(format!("пропатчен (сигнатур: {patched})")),
        _ => Err(format!(
            "{}: смешанное состояние; выполните patch или restore",
            path.display()
        )),
    }
}

fn is_target_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    name.starts_with("language_server") || name == "agy" || name == "agy.exe"
}

fn insert_target(targets: &mut BTreeSet<PathBuf>, path: PathBuf) {
    if path.is_file() && is_target_file(&path) {
        targets.insert(fs::canonicalize(&path).unwrap_or(path));
    }
}

fn scan_directory(targets: &mut BTreeSet<PathBuf>, directory: &Path) {
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            insert_target(targets, entry.path());
        }
    }
}

fn targets_in_root(root: &Path) -> BTreeSet<PathBuf> {
    let mut targets = BTreeSet::new();
    for file in [
        root.join("agy.exe"),
        root.join("agy"),
        root.join("agy").join("agy.exe"),
        root.join("resources").join("bin").join("language_server.exe"),
        root.join("resources").join("bin").join("language_server"),
    ] {
        insert_target(&mut targets, file);
    }
    for directory in [
        root.to_path_buf(),
        root.join("resources").join("bin"),
        root.join("resources")
            .join("app")
            .join("extensions")
            .join("antigravity")
            .join("bin"),
    ] {
        scan_directory(&mut targets, &directory);
    }
    targets
}

fn discover_targets(path: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    if let Some(path) = path {
        if path.is_file() {
            if !is_target_file(path) {
                return Err(format!(
                    "{}: ожидался language_server*, agy или agy.exe",
                    path.display()
                ));
            }
            return Ok(vec![fs::canonicalize(path).unwrap_or(path.to_path_buf())]);
        }
        if !path.is_dir() {
            return Err(format!("{}: путь не существует", path.display()));
        }
        let targets: Vec<_> = targets_in_root(path).into_iter().collect();
        if targets.is_empty() {
            return Err(format!(
                "{}: файлы language_server* и agy не найдены",
                path.display()
            ));
        }
        return Ok(targets);
    }

    let mut roots = Vec::new();
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        for name in ["Antigravity", "Antigravity IDE"] {
            roots.push(local.join("Programs").join(name));
            roots.push(local.join(name));
        }
        roots.push(local.join("agy"));
    }
    for variable in ["PROGRAMFILES", "PROGRAMFILES(X86)"] {
        if let Some(program_files) = env::var_os(variable) {
            for name in ["Antigravity", "Antigravity IDE"] {
                roots.push(PathBuf::from(&program_files).join(name));
            }
        }
    }
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        let home = PathBuf::from(home);
        roots.push(home.join(".gemini").join("bin"));
        roots.push(home.join(".agy").join("bin"));
    }

    let mut targets = BTreeSet::new();
    for root in roots {
        targets.extend(targets_in_root(&root));
    }
    if targets.is_empty() {
        return Err(
            "Antigravity не найден в стандартных папках; укажите папку установки аргументом"
                .into(),
        );
    }
    Ok(targets.into_iter().collect())
}

fn execute(action: Action, path: Option<&Path>) -> Result<(), String> {
    let targets = discover_targets(path)?;
    let mut errors = Vec::new();
    for target in targets {
        let result = match action {
            Action::Patch => change_file(&target, ORIGINAL, PATCHED).map(|change| {
                if change.already_in_state {
                    "уже пропатчен".to_string()
                } else {
                    format!("пропатчен, замен: {}", change.replacements)
                }
            }),
            Action::Restore => change_file(&target, PATCHED, ORIGINAL).map(|change| {
                if change.already_in_state {
                    "уже восстановлен".to_string()
                } else {
                    format!("восстановлен, замен: {}", change.replacements)
                }
            }),
            Action::Status => status_file(&target),
        };
        match result {
            Ok(message) => println!("{}: {message}", target.display()),
            Err(error) => {
                eprintln!("ОШИБКА: {error}");
                errors.push(error);
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("ошибок: {}", errors.len()))
    }
}

fn run(args: Vec<OsString>) -> Result<(), String> {
    if args.is_empty() {
        usage();
        return Ok(());
    }
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        usage();
        return Ok(());
    }
    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        println!("antigravity-patch {VERSION}\n{ORIGIN_NOTICE}");
        return Ok(());
    }
    if args.len() > 2 {
        return Err("слишком много аргументов; используйте --help".into());
    }
    let action = match args[0].to_str() {
        Some("patch") => Action::Patch,
        Some("restore") => Action::Restore,
        Some("status") => Action::Status,
        _ => return Err("неизвестная команда; используйте --help".into()),
    };
    execute(action, args.get(1).map(PathBuf::from).as_deref())
}

fn main() {
    if let Err(error) = run(env::args_os().skip(1).collect()) {
        eprintln!("ОШИБКА: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "antigravity-patch-test-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn replacement_covers_plain_and_prefixed_fields() {
        let mut data = b"ineligible ineligible_tiers eligible".to_vec();
        assert_eq!(replace_all(&mut data, ORIGINAL, PATCHED), 2);
        assert_eq!(data, b"inexigible inexigible_tiers eligible");
        assert_eq!(replace_all(&mut data, PATCHED, ORIGINAL), 2);
        assert_eq!(data, b"ineligible ineligible_tiers eligible");
    }

    #[test]
    fn patch_status_and_restore_are_idempotent_and_byte_exact() {
        let directory = TestDir::new();
        let target = directory.0.join("language_server.exe");
        let original = b"prefix\0ineligible\0ineligible_tiers\0suffix".to_vec();
        fs::write(&target, &original).unwrap();

        assert_eq!(
            change_file(&target, ORIGINAL, PATCHED).unwrap(),
            Change {
                replacements: 2,
                already_in_state: false
            }
        );
        assert!(status_file(&target).unwrap().contains("пропатчен"));
        assert!(change_file(&target, ORIGINAL, PATCHED)
            .unwrap()
            .already_in_state);

        assert_eq!(
            change_file(&target, PATCHED, ORIGINAL).unwrap(),
            Change {
                replacements: 2,
                already_in_state: false
            }
        );
        assert_eq!(fs::read(&target).unwrap(), original);
        assert!(change_file(&target, PATCHED, ORIGINAL)
            .unwrap()
            .already_in_state);
    }

    #[test]
    fn unsupported_file_is_not_modified() {
        let directory = TestDir::new();
        let target = directory.0.join("agy.exe");
        let original = b"unknown binary";
        fs::write(&target, original).unwrap();
        assert!(change_file(&target, ORIGINAL, PATCHED).is_err());
        assert_eq!(fs::read(&target).unwrap(), original);
    }

    #[test]
    fn discovery_finds_language_servers_and_ignores_other_files() {
        let directory = TestDir::new();
        let bin = directory.0.join("resources").join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("language_server.exe"), ORIGINAL).unwrap();
        fs::write(bin.join("language_server_helper"), ORIGINAL).unwrap();
        fs::write(bin.join("unrelated.exe"), ORIGINAL).unwrap();

        let targets = discover_targets(Some(&directory.0)).unwrap();
        assert_eq!(targets.len(), 2);
        assert!(targets.iter().all(|path| is_target_file(path)));
    }
}
