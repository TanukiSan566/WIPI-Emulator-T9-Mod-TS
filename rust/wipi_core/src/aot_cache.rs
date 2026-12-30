//! ARM 预编译结果的磁盘缓存：同一游戏第二次启动直接读取，不再重新编译。
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

/// 所有游戏的缓存总上限。单个游戏约 20~35 MB。
const LIMIT: u64 = 300 * 1024 * 1024;

/// 换了构建就换目录：补丁改了生成代码时，上游的缓存版本号不一定跟着变。
fn build_id() -> &'static str {
    option_env!("GITHUB_SHA").unwrap_or(env!("CARGO_PKG_VERSION"))
}

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// data_dir 是 `games/<id>/data`。
pub fn set_dir(data_dir: &Path) {
    let base = data_dir.join("aot");
    // 删掉旧构建留下的缓存
    for e in fs::read_dir(&base).into_iter().flatten().flatten() {
        if e.file_name() != build_id() {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    *DIR.lock().unwrap() = Some(base.join(build_id()));
}

/// 超过上限时从最久没用的删起，`keep` 不删。
fn prune(games: &Path, keep: &Path, limit: u64) {
    let list = |p: &Path| fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = list(games)
        .iter()
        .flat_map(|g| list(&g.join("data/aot")))
        .flat_map(|build| list(&build))
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), f))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if path != keep && fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

pub struct FileCache(PathBuf);

pub fn get() -> Option<Box<dyn wie_core_arm_native::NativeCache>> {
    let dir = DIR.lock().unwrap().clone()?;
    Some(Box::new(FileCache(dir)))
}

impl FileCache {
    fn path(&self, key: &[u8; 32]) -> PathBuf {
        self.0.join(key.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }
}

impl wie_core_arm_native::NativeCache for FileCache {
    fn load(&mut self, key: &[u8; 32]) -> wie_util::Result<Option<Vec<u8>>> {
        let path = self.path(key);
        let bytes = fs::read(&path).ok();
        // 记下最近使用时间，清理时先删久未游玩的
        if bytes.is_some()
            && let Ok(f) = fs::File::options().append(true).open(&path)
        {
            let _ = f.set_modified(SystemTime::now());
        }
        Ok(bytes)
    }

    // 写缓存失败不影响游戏：先写临时文件再改名，避免中途退出留下半个文件
    fn store(&mut self, key: &[u8; 32], artifact: &[u8]) -> wie_util::Result<()> {
        let path = self.path(key);
        let tmp = path.with_extension("tmp");
        if let Err(e) = fs::create_dir_all(&self.0).and_then(|_| fs::write(&tmp, artifact)).and_then(|_| fs::rename(&tmp, &path)) {
            tracing::warn!("aot cache write failed: {e}");
            let _ = fs::remove_file(&tmp);
        } else if let Some(games) = self.0.ancestors().nth(4) {
            // self.0 = games/<id>/data/aot/<build>
            prune(games, &path, LIMIT);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_removes_oldest_and_keeps_new_one() {
        let root = std::env::temp_dir().join(format!("aot-prune-{}", std::process::id()));
        let files: Vec<PathBuf> = (0..3).map(|i| root.join(format!("g{i}/data/aot/b/k"))).collect();
        for (i, f) in files.iter().enumerate() {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, [0u8; 10]).unwrap();
            let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100 + i as u64);
            fs::File::options().append(true).open(f).unwrap().set_modified(t).unwrap();
        }
        prune(&root, &files[0], 20);
        assert!(files[0].exists() && !files[1].exists() && files[2].exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
