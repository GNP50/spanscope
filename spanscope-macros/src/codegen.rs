//! Compiler options of the annotated crate, for the profile's build facts.
//!
//! A macro runs inside the compiler, so the process arguments are those of `rustc`.
//! They say more than a build script could: Cargo tells it neither the link-time
//! optimization nor the number of codegen units.

/// Options that change how fast the code is. Others may hold paths of the machine.
const REPORTED: [&str; 9] = [
    "opt-level",
    "lto",
    "linker-plugin-lto",
    "codegen-units",
    "target-cpu",
    "target-feature",
    "debug-assertions",
    "overflow-checks",
    "panic",
];

/// Reported options separated by spaces, `opt-level` always among them.
pub(crate) fn codegen_options() -> String {
    // `args` would panic on arguments that are not Unicode.
    let arguments = std::env::args_os().skip(1);
    reported(arguments.map(|argument| argument.to_string_lossy().into_owned()))
}

fn reported(arguments: impl Iterator<Item = String>) -> String {
    // The last of several values wins, as in the compiler. `target-feature` adds up.
    let mut options = std::collections::BTreeMap::<String, String>::new();
    let mut arguments = arguments.peekable();
    while let Some(argument) = arguments.next() {
        let option = match argument.as_str() {
            "-C" | "--codegen" => match arguments.next() {
                Some(option) => option,
                None => break,
            },
            "-O" => "opt-level=3".into(),
            other => match other
                .strip_prefix("--codegen=")
                .or_else(|| other.strip_prefix("-C"))
            {
                Some(option) => option.into(),
                None => continue,
            },
        };
        let (name, value) = option.split_once('=').unwrap_or((&option, "yes"));
        let name = name.replace('_', "-");
        if !REPORTED.contains(&name.as_str()) || value.contains(char::is_whitespace) {
            continue;
        }
        match options.get_mut(&name) {
            Some(known) if name == "target-feature" => {
                known.push(',');
                known.push_str(value);
            }
            _ => {
                options.insert(name, value.into());
            }
        }
    }
    options
        .entry("opt-level".into())
        .or_insert_with(|| "0".into());
    let options = options
        .iter()
        .map(|(name, value)| format!("{name}={value}"));
    options.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::reported;

    fn of(arguments: &str) -> String {
        reported(arguments.split(' ').map(str::to_owned))
    }

    #[test]
    fn keeps_only_options_that_change_speed() {
        assert_eq!(
            of(
                "--crate-name app src/main.rs -C opt-level=3 -C lto=fat -Ccodegen-units=1 \
                --codegen=target-cpu=native -C incremental=/home/me/target -C metadata=1f \
                -L dependency=/home/me/deps"
            ),
            "codegen-units=1 lto=fat opt-level=3 target-cpu=native"
        );
    }

    #[test]
    fn later_options_win_and_features_add_up() {
        assert_eq!(of("-O -C opt-level=1"), "opt-level=1");
        assert_eq!(
            of("-C target-feature=+avx2 -C target_feature=+fma"),
            "opt-level=0 target-feature=+avx2,+fma"
        );
        assert_eq!(
            of("-C linker-plugin-lto -C"),
            "linker-plugin-lto=yes opt-level=0"
        );
    }
}
