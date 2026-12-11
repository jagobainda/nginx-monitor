use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use crate::args::Config;

const NAMES: [&str; 3] = ["interval", "source", "sections"];
const LIMIT: u64 = 64 * 1024;

pub fn path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let directory = |name| {
        env(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let app_data = || cfg!(windows).then(|| directory("APPDATA")).flatten();
    let home = || Some(directory("HOME")?.join(".config"));
    let parent = directory("XDG_CONFIG_HOME")
        .or_else(app_data)
        .or_else(home)?;
    Some(parent.join("nginx-monitor").join("config"))
}

pub fn load(path: &Path, config: &mut Config) {
    let Ok(text) = read(path) else {
        return;
    };
    for (name, value) in text.lines().filter_map(setting) {
        if NAMES.contains(&name) {
            let _ = config.set(name, value);
        }
    }
}

pub fn save(path: &Path, name: &str, value: &str) -> io::Result<()> {
    let text = match fs::metadata(path) {
        Ok(metadata) if metadata.permissions().readonly() => {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        _ => read(path)?,
    };
    let is_same = |line: &&str| setting(line).is_some_and(|(other, _)| other == name);
    let changed = format!("{name}={value}");
    let mut lines: Vec<_> = text.lines().collect();
    if !lines.iter().any(is_same) {
        lines.push(&changed);
    }
    for line in lines.iter_mut().filter(|line| is_same(line)) {
        *line = &changed;
    }

    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let temporary = path.with_extension("tmp");
    let _ = fs::remove_file(&temporary);
    File::create_new(&temporary)?.write_all((lines.join("\n") + "\n").as_bytes())?;
    fs::rename(temporary, path)
}

fn read(path: &Path) -> io::Result<String> {
    if !fs::metadata(path)?.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut text = String::new();
    let size = File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    if size as u64 > LIMIT {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(text)
}

fn setting(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim()))
}

#[cfg(test)]
mod tests {
    use std::{
        env, process,
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use super::*;
    use crate::args::{Section, Source};

    struct Fixture {
        root: PathBuf,
        path: PathBuf,
    }

    impl Fixture {
        fn missing() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = env::temp_dir().join(format!(
                "nginx-monitor-config-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            Self {
                path: root.join("nginx-monitor").join("config"),
                root,
            }
        }

        fn empty() -> Self {
            let fixture = Self::missing();
            fs::create_dir_all(fixture.path.parent().unwrap()).unwrap();
            fixture
        }

        fn with(content: impl AsRef<[u8]>) -> Self {
            let fixture = Self::empty();
            fs::write(&fixture.path, content).unwrap();
            fixture
        }

        fn loaded(&self) -> Config {
            let mut config = Config::default();
            load(&self.path, &mut config);
            config
        }

        fn save(&self, value: &str) -> io::Result<()> {
            save(&self.path, "interval", value)
        }

        fn content(&self) -> String {
            fs::read_to_string(&self.path).unwrap()
        }

        fn files(&self) -> usize {
            fs::read_dir(self.path.parent().unwrap()).unwrap().count()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn every(seconds: u64) -> Config {
        Config {
            interval: Duration::from_secs(seconds),
            ..Config::default()
        }
    }

    fn padded(size: u64) -> String {
        let setting = "interval=5\n";
        let padding = " ".repeat(size as usize - setting.len());
        format!("{setting}{padding}")
    }

    fn path_with(variables: &[(&str, &Path)]) -> Option<PathBuf> {
        path(|name| {
            let (_, value) = variables.iter().find(|(key, _)| *key == name)?;
            Some(value.to_str().unwrap().to_string())
        })
    }

    #[test]
    fn the_path_follows_the_environment() {
        let base = env::temp_dir();
        let [xdg, app_data, home] = ["xdg", "app data", "home"].map(|name| base.join(name));
        let config = |parent: &Path| Some(parent.join("nginx-monitor").join("config"));
        let in_home = config(&home.join(".config"));
        let without_xdg = if cfg!(windows) {
            config(&app_data)
        } else {
            in_home.clone()
        };

        let others = [("APPDATA", &*app_data), ("HOME", &*home)];
        assert_eq!(path_with(&others), without_xdg);
        assert_eq!(path_with(&others[1..]), in_home);
        for (value, expected) in [
            (xdg.as_path(), config(&xdg)),
            (Path::new("relative"), without_xdg.clone()),
            (Path::new(""), without_xdg.clone()),
        ] {
            let variables = [others[0], others[1], ("XDG_CONFIG_HOME", value)];

            assert_eq!(path_with(&variables), expected);
        }
    }

    #[test]
    fn without_an_absolute_directory_there_is_no_path() {
        let relative = Path::new("relative");

        assert_eq!(path_with(&[]), None);
        assert_eq!(
            path_with(&[("XDG_CONFIG_HOME", relative), ("HOME", relative)]),
            None
        );
    }

    #[test]
    fn without_a_file_nothing_changes() {
        assert_eq!(Fixture::missing().loaded(), Config::default());
        assert_eq!(Fixture::empty().loaded(), Config::default());
    }

    #[test]
    fn what_is_saved_is_loaded() {
        let fixture = Fixture::missing();

        fixture.save("5").unwrap();
        assert_eq!(fixture.loaded(), every(5));

        fixture.save("10").unwrap();
        assert_eq!(fixture.loaded(), every(10));
        assert_eq!(fixture.content(), "interval=10\n");
        assert_eq!(fixture.files(), 1);
    }

    #[test]
    fn loading_ignores_what_it_does_not_know() {
        for content in [
            "interval=5",
            "interval=5\r\n",
            " interval = 5 \n",
            "interval=2\ninterval=5\n",
            "interval=5\ninterval=0\ninterval=secret\ninterval\n=\n\n",
            "source=secret\ninterval=5\nsource\nsource=\n",
            "url=http://example.com/\nlog=secret\ncolor=256\ninterval=5\n",
            "Interval=2\n--interval=2\n\u{1b}]0;x\u{7}\ninterval=5\n",
        ] {
            assert_eq!(Fixture::with(content).loaded(), every(5), "{content:?}");
        }
    }

    #[test]
    fn the_source_and_the_sections_are_loaded() {
        let content = "source=file\nsections=requests,new-connections\ninterval=5\n";
        let mut expected = every(5);
        expected.source = Source::File;
        expected.sections.toggle(Section::Connections);

        assert_eq!(Fixture::with(content).loaded(), expected);
    }

    #[test]
    fn saving_replaces_only_its_line() {
        for (content, expected) in [
            ("", "interval=2\n"),
            ("other=1", "other=1\ninterval=2\n"),
            ("a=1\ninterval=5\n\nb = 2\n", "a=1\ninterval=2\n\nb = 2\n"),
            ("a\r\n interval = 5\r\nb\r\n", "a\ninterval=2\nb\n"),
            ("interval=5\na\ninterval=1\n", "interval=2\na\ninterval=2\n"),
            ("interval2=5\n", "interval2=5\ninterval=2\n"),
        ] {
            let fixture = Fixture::with(content);

            fixture.save("2").unwrap();

            assert_eq!(fixture.content(), expected);
        }
    }

    #[test]
    fn a_file_that_is_not_a_small_text_is_left_alone() {
        for content in [
            b"interval=5\n\xff\xfe".to_vec(),
            padded(LIMIT + 1).into_bytes(),
            padded(16 * LIMIT).into_bytes(),
        ] {
            let fixture = Fixture::with(&content);

            assert_eq!(fixture.loaded(), Config::default());
            assert!(fixture.save("2").is_err());
            assert_eq!(fs::read(&fixture.path).unwrap(), content);
            assert_eq!(fixture.files(), 1);
        }
        assert_eq!(Fixture::with(padded(LIMIT)).loaded(), every(5));
    }

    #[test]
    fn a_directory_in_the_place_of_the_file_is_left_alone() {
        let fixture = Fixture::empty();
        fs::create_dir(&fixture.path).unwrap();

        assert_eq!(fixture.loaded(), Config::default());
        assert!(fixture.save("2").is_err());
        assert!(fixture.path.is_dir());
        assert_eq!(fixture.files(), 1);
    }

    #[test]
    fn a_file_in_the_place_of_the_directory_is_left_alone() {
        let fixture = Fixture::missing();
        fs::write(&fixture.root, "text").unwrap();

        assert_eq!(fixture.loaded(), Config::default());
        assert!(fixture.save("2").is_err());
        assert_eq!(fs::read_to_string(&fixture.root).unwrap(), "text");

        fs::remove_file(&fixture.root).unwrap();
    }

    #[test]
    fn a_read_only_file_is_loaded_but_not_changed() {
        let fixture = Fixture::with("interval=5\n");
        let writable = fs::metadata(&fixture.path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&fixture.path, read_only).unwrap();

        let saved = fixture.save("2");

        assert_eq!(saved.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(fixture.loaded(), every(5));
        assert_eq!(fixture.files(), 1);
        fs::set_permissions(&fixture.path, writable).unwrap();
    }

    #[test]
    fn what_takes_the_place_of_the_temporary_file_is_not_written() {
        let fixture = Fixture::with("interval=5\n");
        fs::create_dir(fixture.path.with_extension("tmp")).unwrap();

        assert!(fixture.save("2").is_err());
        assert_eq!(fixture.loaded(), every(5));
    }

    #[test]
    fn an_interrupted_save_loses_nothing() {
        let fixture = Fixture::with("interval=5\nother=1\n");
        fs::write(fixture.path.with_extension("tmp"), "inter").unwrap();

        assert_eq!(fixture.loaded(), every(5));

        fixture.save("2").unwrap();
        assert_eq!(fixture.content(), "interval=2\nother=1\n");
        assert_eq!(fixture.files(), 1);
    }
}
