// SPDX-License-Identifier: GPL-3.0-or-later
//
// config.json 放在哪里（docs/design-config-location.md 第 2 节）。三种位置：
// - 应用文件夹：exe 旁边有标记文件 eveo-portable.txt。标记跟着文件夹走，拷到别的电脑上直接能用。
// - 自选文件夹：默认文件夹里的 location.json 记着它的绝对路径。
// - 默认：%APPDATA%\EVE-O Preview。
// 应用文件夹只看标记，不看 config.json 像不像本应用的：exe 可能放在「下载」里，旁边别的软件的
// config.json 不能认领，否则内容读不懂时会被当成损坏的配置改名。
// 这里只有规则与两个小文件的读写，配置本身的读写在 config_session。

//! 配置文件的位置。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::atomic_file::write_atomic;

/// 配置文件的名字，各个位置都一样。
pub const CONFIG_FILE_NAME: &str = "config.json";
/// 便携标记的文件名。
pub const MARKER_FILE_NAME: &str = "eveo-portable.txt";
/// 记着自选文件夹的文件名，在默认文件夹里。
pub const POINTER_FILE_NAME: &str = "location.json";
/// location.json 里的键，与 macOS 相同。
const FOLDER_KEY: &str = "configFolder";
/// 标记文件的内容。应用只看文件在不在，这段文字是给翻到它的用户看的。
const MARKER_TEXT: &str = "EVE-O Preview keeps config.json in this folder while this file exists.\r\n\
    Delete this file to go back to the default location.\r\n\
    有这个文件时，EVE-O Preview 使用本文件夹里的 config.json；删掉它就回到默认位置。\r\n";

/// 位置的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationKind {
    /// 默认文件夹。
    Default,
    /// exe 所在的文件夹。
    AppFolder,
    /// 用户自选的文件夹。
    Custom,
}

/// 配置文件的一个位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLocation {
    /// 种类。
    pub kind: LocationKind,
    /// 所在的文件夹。
    pub folder: PathBuf,
}

impl ConfigLocation {
    /// 配置文件的完整路径。
    pub fn config_file(&self) -> PathBuf {
        self.folder.join(CONFIG_FILE_NAME)
    }
}

/// 应用文件夹不能放配置的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFolderProblem {
    /// 不能写（例如 Program Files）。
    NotWritable,
    /// 在临时文件夹里：多半是直接从压缩包里运行的，文件随时会被清掉。
    Temporary,
}

/// 判断位置要用到的两个固定的文件夹。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationRules {
    /// 默认文件夹。
    default_folder: PathBuf,
    /// exe 所在的文件夹；取不到时为 `None`，不提供这种位置。
    app_folder: Option<PathBuf>,
}

impl LocationRules {
    /// 用默认文件夹与 exe 所在的文件夹建规则。两者相同时只当默认文件夹。
    pub fn new(default_folder: impl Into<PathBuf>, app_folder: Option<PathBuf>) -> Self {
        let default_folder = default_folder.into();
        let app_folder = app_folder.filter(|folder| !same_folder(folder, &default_folder));
        Self {
            default_folder,
            app_folder,
        }
    }

    /// 启动时确定位置：先看 exe 旁边的标记，再看 location.json，都没有时用默认文件夹。
    pub fn resolve(&self) -> ConfigLocation {
        if let Some(location) = self.app_location()
            && location.folder.join(MARKER_FILE_NAME).is_file()
        {
            return location;
        }
        // 读不懂或不是绝对路径的记录忽略，用默认文件夹：相对路径会随启动方式指向不同的地方。
        match self.read_pointer() {
            Some(folder) => self.classify(&folder),
            None => self.default_location(),
        }
    }

    /// 默认位置。
    pub fn default_location(&self) -> ConfigLocation {
        ConfigLocation {
            kind: LocationKind::Default,
            folder: self.default_folder.clone(),
        }
    }

    /// 应用文件夹这个位置；取不到 exe 的位置时为 `None`。
    pub fn app_location(&self) -> Option<ConfigLocation> {
        self.app_folder.clone().map(|folder| ConfigLocation {
            kind: LocationKind::AppFolder,
            folder,
        })
    }

    /// 用户选的文件夹算哪一种：正好选中默认或应用文件夹时按那一种处理，免得同一个地方有两种记法。
    pub fn classify(&self, folder: &Path) -> ConfigLocation {
        if same_folder(folder, &self.default_folder) {
            return self.default_location();
        }
        match self.app_location() {
            Some(location) if same_folder(folder, &location.folder) => location,
            _ => ConfigLocation {
                kind: LocationKind::Custom,
                folder: folder.to_owned(),
            },
        }
    }

    /// 应用文件夹能不能放配置。`writable` 是平台层真的写一次文件试出来的，`temp` 是系统的临时文件夹。
    pub fn app_folder_problem(&self, writable: bool, temp: &Path) -> Option<AppFolderProblem> {
        let folder = canonical(self.app_folder.as_deref()?);
        if folder.starts_with(canonical(temp)) {
            Some(AppFolderProblem::Temporary)
        } else if writable {
            None
        } else {
            Some(AppFolderProblem::NotWritable)
        }
    }

    /// 把位置记下来，下次启动按它找配置。失败时恢复原来的记录。
    ///
    /// - 到应用文件夹：只写标记。location.json 不动：以后删掉整个应用文件夹时，还能回到之前的位置。
    /// - 到自选文件夹：先写 location.json，再删标记。标记优先，所以删标记才是真正切换的一步。
    /// - 到默认：先删 location.json，再删标记。
    pub fn commit(&self, target: &ConfigLocation) -> io::Result<()> {
        let pointer = self.default_folder.join(POINTER_FILE_NAME);
        let before = fs::read(&pointer).ok();
        let result = match target.kind {
            LocationKind::AppFolder => {
                let marker = target.folder.join(MARKER_FILE_NAME);
                return write_atomic(&marker, MARKER_TEXT.as_bytes(), "marker");
            }
            LocationKind::Custom => {
                // 路径不是合法 Unicode 时（极少见）存不下来，报错而不是存一个打不开的路径。
                let folder = target.folder.to_str().ok_or(io::ErrorKind::InvalidInput)?;
                let text = serde_json::to_vec_pretty(&json!({ FOLDER_KEY: folder }))?;
                write_atomic(&pointer, &text, "location")
            }
            LocationKind::Default => remove_if_exists(&pointer),
        };
        let result = result.and_then(|()| match &self.app_folder {
            Some(folder) => remove_if_exists(&folder.join(MARKER_FILE_NAME)),
            None => Ok(()),
        });
        // 标记删不掉时位置没有切换，把 location.json 改回原样，两边保持一致。
        if result.is_err() {
            let _ = match before {
                Some(bytes) => write_atomic(&pointer, &bytes, "location"),
                None => remove_if_exists(&pointer),
            };
        }
        result
    }

    /// 读 location.json 里的文件夹。文件不在、读不懂或不是绝对路径时返回 `None`。
    fn read_pointer(&self) -> Option<PathBuf> {
        let bytes = fs::read(self.default_folder.join(POINTER_FILE_NAME)).ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        let folder = PathBuf::from(value.get(FOLDER_KEY)?.as_str()?);
        folder.is_absolute().then_some(folder)
    }
}

/// 删除一个文件；本来就没有也算成功。
pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// 两个路径是不是同一个文件夹：大小写、短文件名与末尾的分隔符不同时也认得出来。
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || canonical(a) == canonical(b)
}

/// 规范化的路径；文件夹不存在时原样返回。只用来比较，不存也不显示（Windows 上带 `\\?\` 前缀）。
fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_session::tests::TempDir;

    /// 建一组规则：默认文件夹与应用文件夹都在临时目录里，且都已建好。
    fn rules(dir: &TempDir) -> LocationRules {
        LocationRules::new(dir.folder("roaming"), Some(dir.folder("app")))
    }

    /// 没有任何记录时用默认位置；exe 旁边有别的软件的 config.json 也不认领。
    #[test]
    fn foreign_config_next_to_exe_is_not_claimed() {
        let dir = TempDir::new("loc-foreign");
        let rules = rules(&dir);
        fs::write(dir.0.join("app").join(CONFIG_FILE_NAME), "{}").unwrap();
        assert_eq!(rules.resolve(), rules.default_location());
    }

    /// 三种位置记下来后都能重新找到；标记优先于 location.json，回到默认后两个记录都没有了。
    #[test]
    fn committed_location_is_found_again() {
        let dir = TempDir::new("loc-commit");
        let rules = rules(&dir);
        let custom = rules.classify(&dir.folder("custom"));
        assert_eq!(custom.kind, LocationKind::Custom);
        rules.commit(&custom).unwrap();
        assert_eq!(rules.resolve(), custom);
        let app = rules.app_location().unwrap();
        rules.commit(&app).unwrap();
        assert_eq!(rules.resolve(), app);
        // 从应用文件夹到自选文件夹：标记必须删掉，否则下次还会选中应用文件夹。
        rules.commit(&custom).unwrap();
        assert_eq!(rules.resolve(), custom);
        rules.commit(&rules.default_location()).unwrap();
        assert_eq!(rules.resolve(), rules.default_location());
        assert_eq!(fs::read_dir(dir.0.join("roaming")).unwrap().count(), 0);
    }

    /// 应用文件夹整个删掉后，回到迁移之前的位置。
    #[test]
    fn deleting_app_folder_returns_to_previous_location() {
        let dir = TempDir::new("loc-deleted");
        let rules = rules(&dir);
        let custom = rules.classify(&dir.folder("custom"));
        rules.commit(&custom).unwrap();
        rules.commit(&rules.app_location().unwrap()).unwrap();
        fs::remove_dir_all(dir.0.join("app")).unwrap();
        assert_eq!(rules.resolve(), custom);
    }

    /// location.json 读不懂或是相对路径时用默认位置。
    #[test]
    fn unusable_pointer_is_ignored() {
        let dir = TempDir::new("loc-pointer");
        let rules = rules(&dir);
        for text in [
            "",
            "[]",
            r#"{"configFolder": 3}"#,
            r#"{"configFolder": "relative"}"#,
        ] {
            fs::write(dir.0.join("roaming").join(POINTER_FILE_NAME), text).unwrap();
            assert_eq!(rules.resolve(), rules.default_location(), "{text}");
        }
    }

    /// 标记删不掉（这里用同名的文件夹模拟）时报错，location.json 恢复原样。
    #[test]
    fn failed_commit_restores_pointer() {
        let dir = TempDir::new("loc-undo");
        let rules = rules(&dir);
        let first = rules.classify(&dir.folder("first"));
        rules.commit(&first).unwrap();
        dir.folder("app/eveo-portable.txt");
        let second = rules.classify(&dir.folder("second"));
        assert!(rules.commit(&second).is_err());
        assert_eq!(rules.resolve(), first);
    }

    /// 选中默认或应用文件夹时按那一种算；exe 就在默认文件夹里时没有「应用文件夹」这种位置。
    #[test]
    fn chosen_folder_is_classified() {
        let dir = TempDir::new("loc-classify");
        let rules = rules(&dir);
        let same = dir.0.join("app").join("..").join("roaming");
        assert_eq!(rules.classify(&same).kind, LocationKind::Default);
        assert_eq!(rules.classify(&dir.0.join("app")).kind, LocationKind::AppFolder);
        let merged = LocationRules::new(dir.0.join("roaming"), Some(dir.0.join("roaming")));
        assert_eq!(merged.app_location(), None);
    }

    /// 不能写与在临时文件夹里分别说明；临时文件夹先判断（它通常是可写的）。
    #[test]
    fn app_folder_problems() {
        let dir = TempDir::new("loc-problem");
        let rules = rules(&dir);
        let elsewhere = dir.folder("elsewhere");
        assert_eq!(rules.app_folder_problem(true, &elsewhere), None);
        assert_eq!(
            rules.app_folder_problem(false, &elsewhere),
            Some(AppFolderProblem::NotWritable)
        );
        assert_eq!(
            rules.app_folder_problem(true, &dir.0),
            Some(AppFolderProblem::Temporary)
        );
    }
}
