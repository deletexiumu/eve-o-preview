// SPDX-License-Identifier: GPL-3.0-or-later
//
// config_session 的测试：在临时目录里走真实的文件。每个用例一个目录，下面有 roaming（默认）、app（exe 旁边）
// 与 custom（自选）三个文件夹。macOS 的 ConfigSessionTests 用同样的情形。

use super::*;
use crate::config_location::{CONFIG_FILE_NAME, MARKER_FILE_NAME};

/// 每个用例一个独立的临时目录，用完删掉。config_location 与 config_watch 的测试也用它。
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    /// 建一个空目录，名字里带进程号，几个测试进程同时跑也不会撞上。
    pub(crate) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("eveo-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 建一个子文件夹并返回它的路径。
    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let folder = self.0.join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// 某个文件夹里的配置文件。
    fn config(&self, folder: &str) -> PathBuf {
        self.0.join(folder).join(CONFIG_FILE_NAME)
    }

    /// 位置的规则；三个文件夹都已建好。
    fn rules(&self) -> LocationRules {
        self.folder("custom");
        LocationRules::new(self.folder("roaming"), Some(self.folder("app")))
    }

    /// 像启动时那样打开。
    fn open(&self) -> Opened {
        ConfigSession::open(self.rules(), "s0")
    }

    /// 某个文件夹里名字含 `part` 的文件有几个。
    fn count(&self, folder: &str, part: &str) -> usize {
        fs::read_dir(self.0.join(folder))
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(part))
            .count()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 一份能认出来的配置：默认配置加上指定的不透明度。
fn sample(opacity: f64) -> AppConfig {
    let mut config = normalized(default_config()).config;
    config.profiles[0].thumbnail.opacity = opacity;
    config
}

/// 打开一个已有配置的默认位置。
fn opened(dir: &TempDir, config: &AppConfig) -> ConfigSession {
    dir.rules();
    fs::write(dir.config("roaming"), encode(config)).unwrap();
    dir.open().session
}

/// 读出某个文件夹里的配置。
fn stored(dir: &TempDir, folder: &str) -> AppConfig {
    decode_bytes(&fs::read(dir.config(folder)).unwrap())
        .unwrap()
        .config
}

/// 第一次运行：默认配置算作还没保存，保存一次后不再重复写。
#[test]
fn first_run_saves_default_once() {
    let dir = TempDir::new("first");
    let Opened {
        mut session, config, ..
    } = dir.open();
    // 文件还不存在，默认配置也要写一次，用户才能在文件夹里找到它。
    assert!(session.is_dirty(&config));
    assert_eq!(session.save(&config, "s"), SaveOutcome::Saved(None));
    assert_eq!(session.save(&config, "s"), SaveOutcome::Unchanged);
    assert_eq!(stored(&dir, "roaming"), config);
}

/// 一键迁移到应用文件夹：立即生效，重启后从那里读，原来的文件留着，之后的改动只写新位置。
#[test]
fn moves_to_app_folder_and_survives_restart() {
    let dir = TempDir::new("app");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let target = session.rules().app_location().unwrap();
    let outcome = session.move_to(&target, Resolution::Ask, &config, "s").unwrap();
    assert_eq!(outcome, MoveOutcome::Moved);
    let changed = sample(0.7);
    assert_eq!(session.save(&changed, "s"), SaveOutcome::Saved(None));
    // 像重新启动那样从头打开：位置从标记文件里认出来。
    let restarted = dir.open();
    assert_eq!(restarted.session.location(), &target);
    assert_eq!(restarted.config, changed);
    // 默认位置里还是迁移那一刻的内容，回滚到旧版本时可以用。
    assert_eq!(stored(&dir, "roaming"), config);
}

/// 整个应用文件夹拷到另一台电脑（默认文件夹是空的）：直接用里面的配置。
#[test]
fn portable_folder_works_on_another_computer() {
    let dir = TempDir::new("portable");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let target = session.rules().app_location().unwrap();
    session.move_to(&target, Resolution::Ask, &config, "s").unwrap();
    // 另一台电脑：默认文件夹是空的，只有 exe 旁边的文件跟了过去。
    let other = LocationRules::new(dir.folder("other-pc"), Some(dir.0.join("app")));
    assert_eq!(ConfigSession::open(other, "s").config, config);
}

/// 自选文件夹与恢复默认：恢复时直接覆盖留下的旧副本，先存一份，不用问。
#[test]
fn custom_folder_and_back_to_default() {
    let dir = TempDir::new("custom");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let custom = session.rules().classify(&dir.0.join("custom"));
    session.move_to(&custom, Resolution::Ask, &config, "s").unwrap();
    assert_eq!(dir.open().session.location(), &custom);
    // 再选同一个文件夹（写法不同）什么也不做，不会把正在用的配置当成「已有的」。
    let same = session
        .rules()
        .classify(&dir.0.join("custom").join("..").join("custom"));
    let again = session.move_to(&same, Resolution::Ask, &config, "s");
    assert_eq!(again, Ok(MoveOutcome::AlreadyThere));
    let changed = sample(0.6);
    let default = session.rules().default_location();
    let outcome = session.move_to(&default, Resolution::Ask, &changed, "s").unwrap();
    assert_eq!(outcome, MoveOutcome::Moved);
    assert_eq!(dir.open().config, changed);
    // 被盖掉的旧副本另存了一份。
    assert_eq!(dir.count("roaming", "replaced"), 1);
    // 自选文件夹里的那份原样留着：别的电脑可能还在用。
    assert_eq!(stored(&dir, "custom"), config);
}

/// 目标里已有本应用的配置：先问；使用时一个字节都不动，覆盖时先存副本。
#[test]
fn existing_config_needs_a_choice() {
    let dir = TempDir::new("conflict");
    let (mine, theirs) = (sample(0.5), sample(0.9));
    let mut session = opened(&dir, &mine);
    fs::write(dir.config("custom"), encode(&theirs)).unwrap();
    let custom = session.rules().classify(&dir.0.join("custom"));
    let ask = session.move_to(&custom, Resolution::Ask, &mine, "s").unwrap();
    assert_eq!(ask, MoveOutcome::Conflict);
    assert_eq!(session.location().kind, LocationKind::Default);
    // 使用那份：内存里换成对方的配置，且不需要再写盘。
    let used = session.move_to(&custom, Resolution::UseExisting, &mine, "s");
    assert_eq!(used, Ok(MoveOutcome::Switched(Box::new(theirs.clone()))));
    assert!(!session.is_dirty(&theirs));
    // 换回默认再来一次，这回覆盖。
    let session = opened(&dir, &mine);
    session
        .rules()
        .commit(&session.rules().default_location())
        .unwrap();
    let mut again = dir.open().session;
    drop(session);
    let moved = again.move_to(&custom, Resolution::Overwrite, &mine, "s").unwrap();
    // 覆盖：那里换成当前的配置，对方原来的另存一份。
    assert_eq!(moved, MoveOutcome::Moved);
    assert_eq!(stored(&dir, "custom"), mine);
    assert_eq!(dir.count("custom", "replaced"), 1);
}

/// 别的软件的 config.json 与版本太新的配置：怎么选都报错，文件与位置都不变。
#[test]
fn foreign_or_newer_target_is_refused() {
    let dir = TempDir::new("refuse");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let target = session.rules().app_location().unwrap();
    let newer = r#"{"schemaVersion": 99, "profiles": []}"#;
    for (text, is_foreign) in [("{\"theme\": 1}", true), ("not json", true), (newer, false)] {
        fs::write(dir.config("app"), text).unwrap();
        // 三种选择都要拒绝：界面不该问，问了也不能照做。
        for resolution in [Resolution::Ask, Resolution::UseExisting, Resolution::Overwrite] {
            let error = session.move_to(&target, resolution, &config, "s").unwrap_err();
            assert_eq!(error == MoveError::Foreign, is_foreign, "{text}");
        }
        assert_eq!(fs::read_to_string(dir.config("app")).unwrap(), text);
    }
    assert_eq!(dir.open().session.location().kind, LocationKind::Default);
}

/// 记录新位置失败（标记的位置被一个文件夹占了）：目标文件恢复原样，仍用原来的位置。
#[test]
fn failed_move_is_undone() {
    let dir = TempDir::new("undo");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    // 同名的文件夹让写标记这一步失败；这时目标的 config.json 已经写好了。
    dir.folder(&format!("app/{MARKER_FILE_NAME}"));
    let target = session.rules().app_location().unwrap();
    let error = session
        .move_to(&target, Resolution::Ask, &config, "s")
        .unwrap_err();
    assert!(matches!(error, MoveError::Io(_)));
    assert!(!dir.config("app").exists());
    assert_eq!(session.location().kind, LocationKind::Default);
}

/// 手工改了文件：读入新配置，且不写回（排版保持用户写的样子）。
#[test]
fn external_edit_is_adopted_without_write_back() {
    let dir = TempDir::new("edit");
    let mut session = opened(&dir, &sample(0.5));
    let edited = sample(0.8);
    // 压成一行，与应用自己的排版不同。
    let bytes = serde_json::to_vec(&edited).unwrap();
    fs::write(dir.config("roaming"), &bytes).unwrap();
    let writes = session.writes().load(Ordering::SeqCst);
    assert_eq!(session.external(writes, bytes.clone()), Some(edited.clone()));
    assert_eq!(session.save(&edited, "s"), SaveOutcome::Unchanged);
    assert_eq!(fs::read(dir.config("roaming")).unwrap(), bytes);
    // 同一份内容再送来一次不算改动。
    assert_eq!(session.external(writes, bytes), None);
}

/// 后台读到旧内容之后应用又写了盘：那份旧内容不能把刚保存的改动冲掉。
#[test]
fn stale_content_is_dropped() {
    let dir = TempDir::new("stale");
    let old = sample(0.5);
    let mut session = opened(&dir, &old);
    // 后台线程在这之前读到了旧内容，还没交过来。
    let writes = session.writes().load(Ordering::SeqCst);
    let new = sample(0.6);
    assert_eq!(session.save(&new, "s"), SaveOutcome::Saved(None));
    assert_eq!(session.external(writes, encode(&old).into_bytes()), None);
    assert_eq!(stored(&dir, "roaming"), new);
}

/// 保存前发现文件刚被别的程序改过：以外部改动为准。
#[test]
fn save_yields_to_external_edit() {
    let dir = TempDir::new("yield");
    let mut session = opened(&dir, &sample(0.5));
    // 后台线程一秒才看一次，保存可能抢在它前面。
    let external = sample(0.9);
    fs::write(dir.config("roaming"), encode(&external)).unwrap();
    let outcome = session.save(&sample(0.6), "s");
    assert_eq!(outcome, SaveOutcome::Adopted(Box::new(external.clone())));
    assert_eq!(stored(&dir, "roaming"), external);
}

/// 改坏了文件：说明带行号，继续用原来的设置；改回原样后恢复；这时应用内有改动，先存副本再写。
#[test]
fn broken_edit_is_reported_and_kept_aside() {
    let dir = TempDir::new("broken");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let writes = session.writes().load(Ordering::SeqCst);
    let broken = encode(&config).replacen(',', "", 1).into_bytes();
    fs::write(dir.config("roaming"), &broken).unwrap();
    assert_eq!(session.external(writes, broken.clone()), None);
    assert!(matches!(session.state(), FileState::Invalid(detail) if detail.contains("line")));
    // 改回原样：内容与记着的相同，不算改动，但状态要恢复。
    assert_eq!(session.external(writes, encode(&config).into_bytes()), None);
    assert_eq!(session.state(), &FileState::Ready);
    // 保存时才发现文件是坏的：可能还没写完，第一次先等等；仍是坏的才存副本再写。
    assert_eq!(session.save(&sample(0.6), "s"), SaveOutcome::Held);
    assert_eq!(fs::read(dir.config("roaming")).unwrap(), broken);
    let SaveOutcome::Saved(Some(copy)) = session.save(&sample(0.6), "s") else {
        panic!("应当先存副本再写");
    };
    assert_eq!(fs::read(copy).unwrap(), broken);
    assert_eq!(session.state(), &FileState::Ready);
}

/// 启动时发现文件改错了几个字：不隔离也不覆盖，改好后全部设置都回来。认不出来的内容照旧隔离。
#[test]
fn typo_found_at_startup_is_not_quarantined() {
    let dir = TempDir::new("typo");
    let config = sample(0.5);
    drop(opened(&dir, &config));
    let broken = encode(&config).replacen(',', "", 1);
    fs::write(dir.config("roaming"), &broken).unwrap();
    let mut started = dir.open();
    assert!(!started.session.is_loaded());
    assert_eq!(started.session.save(&sample(0.6), "s"), SaveOutcome::Held);
    // 内存里只是默认值，用户要求覆盖也不做，也不能拿它盖掉别处有效的配置。
    let refused = started.session.overwrite_invalid(&sample(0.6), "s");
    assert_eq!(refused, SaveOutcome::Held);
    fs::write(dir.config("custom"), encode(&config)).unwrap();
    let custom = started.session.rules().classify(&dir.0.join("custom"));
    let moved = started
        .session
        .move_to(&custom, Resolution::Overwrite, &sample(0.6), "s");
    assert_eq!(moved, Ok(MoveOutcome::Conflict));
    assert_eq!(fs::read_to_string(dir.config("roaming")).unwrap(), broken);
    let fixed = encode(&config).into_bytes();
    assert_eq!(started.session.external(0, fixed), Some(config));
    assert!(started.session.is_loaded());

    fs::write(dir.config("roaming"), [0_u8; 64]).unwrap();
    let garbage = dir.open();
    assert!(matches!(
        garbage.warnings[..],
        [ConfigWarning::CorruptFileQuarantined(_)]
    ));
    assert!(garbage.session.is_loaded());
}

/// 自选文件夹里的文件改坏了：不写、不改名，点了「用当前设置覆盖」才写。
#[test]
fn broken_custom_file_is_left_alone() {
    let dir = TempDir::new("broken-custom");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let custom = session.rules().classify(&dir.0.join("custom"));
    session.move_to(&custom, Resolution::Ask, &config, "s").unwrap();
    fs::write(dir.config("custom"), "{ broken").unwrap();
    let changed = sample(0.6);
    assert_eq!(session.save(&changed, "s"), SaveOutcome::Held);
    assert_eq!(fs::read_to_string(dir.config("custom")).unwrap(), "{ broken");
    // 重启后也只是说明原因，不隔离。
    // 用户点了「用当前设置覆盖」。
    assert!(matches!(
        session.overwrite_invalid(&changed, "s"),
        SaveOutcome::Saved(Some(_))
    ));
    assert_eq!(stored(&dir, "custom"), changed);
    assert_eq!(dir.count("custom", "corrupt"), 1);
    // 自选文件夹里的文件可能正被别的电脑编辑，启动时也不能改它的名字。
    fs::write(dir.config("custom"), "{ broken").unwrap();
    let restarted = dir.open().session;
    assert!(matches!(restarted.state(), FileState::Invalid(_)));
    assert_eq!(dir.count("custom", "corrupt"), 1);
}

/// U 盘没插：用默认配置运行、不写盘、不在原路径上新建；插上后读入并恢复写盘。
#[test]
fn missing_custom_folder_recovers_when_it_returns() {
    let dir = TempDir::new("usb");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let custom = session.rules().classify(&dir.0.join("custom"));
    session.move_to(&custom, Resolution::Ask, &config, "s").unwrap();
    fs::rename(dir.0.join("custom"), dir.0.join("unplugged")).unwrap();
    // 运行中拔掉：改动先留在内存里。
    let held = sample(0.6);
    assert_eq!(session.save(&held, "s"), SaveOutcome::Held);
    let rules = LocationRules::new(dir.0.join("roaming"), Some(dir.0.join("app")));
    let mut started = ConfigSession::open(rules, "s");
    assert_eq!(started.session.state(), &FileState::Missing);
    assert_eq!(started.session.save(&sample(0.7), "s"), SaveOutcome::Held);
    assert!(!dir.0.join("custom").exists());
    // 重新插上：后台线程送来内容后，配置换回用户的，写盘也恢复。
    fs::rename(dir.0.join("unplugged"), dir.0.join("custom")).unwrap();
    let bytes = fs::read(dir.config("custom")).unwrap();
    // 一直开着的那个：文件没变，恢复正常，断开期间的改动这时补上。
    let writes = session.writes().load(Ordering::SeqCst);
    assert_eq!(session.external(writes, bytes.clone()), None);
    assert!(session.is_dirty(&held));
    // 重新启动过的那个：读入文件，换掉默认值。
    assert_eq!(started.session.external(0, bytes), Some(config));
    assert_eq!(session.save(&held, "s"), SaveOutcome::Saved(None));
}

/// 自选文件夹不在时恢复默认位置：用默认位置里留下的那份，不拿内存里的默认值盖掉它。
#[test]
fn restoring_default_without_loaded_config_uses_old_copy() {
    let dir = TempDir::new("rescue");
    let config = sample(0.5);
    let mut session = opened(&dir, &config);
    let custom = session.rules().classify(&dir.0.join("custom"));
    session.move_to(&custom, Resolution::Ask, &config, "s").unwrap();
    // U 盘丢了，再也回不来：只能靠恢复默认位置脱困。
    fs::remove_dir_all(dir.0.join("custom")).unwrap();
    let rules = LocationRules::new(dir.0.join("roaming"), Some(dir.0.join("app")));
    let mut started = ConfigSession::open(rules, "s");
    let default = started.session.rules().default_location();
    let outcome = started
        .session
        .move_to(&default, Resolution::Ask, &started.config, "s");
    assert_eq!(outcome, Ok(MoveOutcome::Switched(Box::new(config))));
}

/// 版本太新的外部内容：不读入，也绝不覆盖。
#[test]
fn newer_external_content_is_never_overwritten() {
    let dir = TempDir::new("newer");
    let mut session = opened(&dir, &sample(0.5));
    let text = r#"{"schemaVersion": 99, "profiles": []}"#;
    fs::write(dir.config("roaming"), text).unwrap();
    assert_eq!(session.save(&sample(0.6), "s"), SaveOutcome::Held);
    assert!(matches!(session.state(), FileState::Newer { found: 99, .. }));
    assert_eq!(fs::read_to_string(dir.config("roaming")).unwrap(), text);
}
