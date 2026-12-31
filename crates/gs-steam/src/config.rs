//! `steam.toml`.

/// The file as it is shipped.
pub const SHIPPED: &str = include_str!("../../../plugins/th/configs/steam.toml");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    /// Where `steamclient.so` is. Empty: the usual places.
    pub library: String,
    /// Ask for VAC secure mode.
    pub secure: bool,
    /// The UDP port Steam is told it may use.
    pub port: u16,
    /// Be listed by the master servers.
    pub list: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            library: String::new(),
            secure: true,
            port: 26900,
            list: true,
        }
    }
}

impl Config {
    /// The settings of `text`, and one console line for each thing that is wrong with it. A
    /// wrong value leaves the default.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut config = Self::default();
        let mut wrong = Vec::new();
        let table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(error) => {
                let line = error
                    .span()
                    .map_or(1, |span| text[..span.start].matches('\n').count() + 1);
                let why = error.message().replace('\n', " ");
                wrong.push(format!("steam.toml: line {line}: {why}\n"));
                return (config, wrong);
            }
        };
        for (key, value) in &table {
            let mut bad = |what: &str| {
                wrong.push(format!(
                    "steam.toml: {key}: must be {what}, using the default\n"
                ));
            };
            match key.as_str() {
                "enabled" => match value.as_bool() {
                    Some(on) => config.enabled = on,
                    None => bad("true or false"),
                },
                "secure" => match value.as_bool() {
                    Some(on) => config.secure = on,
                    None => bad("true or false"),
                },
                "list" => match value.as_bool() {
                    Some(on) => config.list = on,
                    None => bad("true or false"),
                },
                "library" => match value.as_str().filter(|path| !path.contains('\0')) {
                    Some(path) => config.library = path.to_string(),
                    None => bad("a path in quotes"),
                },
                "port" => match value.as_integer().and_then(|n| u16::try_from(n).ok()) {
                    Some(port) if port != 0 => config.port = port,
                    _ => bad("a number from 1 to 65535"),
                },
                _ => wrong.push(format!("steam.toml: \"{key}\": no such setting\n")),
            }
        }
        (config, wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_file_is_off_and_says_the_defaults() {
        assert_eq!(Config::parse(SHIPPED), (Config::default(), vec![]));
    }

    #[test]
    fn a_wrong_value_names_the_file_and_the_key() {
        let (config, wrong) = Config::parse("enabled = true\nport = 0\nlist = 3\nnope = 1\n");
        assert_eq!(
            config,
            Config {
                enabled: true,
                ..Config::default()
            }
        );
        assert_eq!(wrong.len(), 3);
        assert!(wrong.iter().any(
            |w| w == "steam.toml: port: must be a number from 1 to 65535, using the default\n"
        ));
        let (_, wrong) = Config::parse("enabled = true\n[[[");
        assert!(wrong[0].starts_with("steam.toml: line 2: "));
    }
}
