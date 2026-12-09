#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects {
    pub tracks: bool,
    pub gusts: bool,
    pub garlands: bool,
    pub throws: bool,
}

impl Default for Effects {
    fn default() -> Self {
        Self { tracks:true, gusts:true, garlands:true, throws:true }
    }
}

#[cfg(windows)]
pub fn user_directory() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|dir|std::path::PathBuf::from(dir).join("DesktopSnow"))
}

#[cfg(windows)]
impl Effects {
    fn path() -> Option<std::path::PathBuf> {
        user_directory().map(|directory|directory.join("settings.conf"))
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key,value)) = line.split_once('=') else { continue; };
            let enabled = match value.trim() {
                "true" => true,
                "false" => false,
                _ => continue,
            };
            match key.trim() {
                "tracks" => settings.tracks = enabled,
                "gusts" => settings.gusts = enabled,
                "garlands" => settings.garlands = enabled,
                "throws" => settings.throws = enabled,
                _ => {}
            }
        }
        settings
    }

    pub fn load() -> Self {
        Self::path().and_then(|path|std::fs::read_to_string(path).ok())
            .map_or_else(Self::default,|text|Self::parse(&text))
    }

    pub fn save(self) -> std::io::Result<()> {
        let Some(path) = Self::path() else {
            return Err(std::io::Error::other("Папка локальных настроек Windows недоступна."));
        };
        let directory = path.parent().expect("settings path has a parent");
        std::fs::create_dir_all(directory)?;
        let temporary = path.with_extension(format!("{}.tmp",std::process::id()));
        std::fs::write(&temporary,format!(
            "tracks={}\ngusts={}\ngarlands={}\nthrows={}\n",
            self.tracks,self.gusts,self.garlands,self.throws,
        ))?;
        if let Err(error) = std::fs::rename(&temporary,&path) {
            let _ = std::fs::remove_file(temporary);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(all(test,windows))]
mod tests {
    use super::*;

    #[test]
    fn switches_load_independently_and_invalid_values_use_defaults() {
        assert_eq!(Effects::parse("tracks=false\ngusts=true\n"),Effects{tracks:false,..Effects::default()});
        assert_eq!(Effects::parse("tracks=unknown\ngusts=false\n"),Effects{gusts:false,..Effects::default()});
        assert_eq!(Effects::parse("garlands=false\nthrows=false\n"),
                   Effects{garlands:false,throws:false,..Effects::default()});
    }
}
