use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ard::private;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::backend::Target;
use crate::failure::{Code, Failure, io as failed_to};
use crate::screen::Screen;

const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Session {
    pub target: Option<Target>,
    pub screen: Option<Screen>,
    pub last_number: u32,
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as u64)
}

pub fn folder() -> Result<PathBuf, Failure> {
    let folder = private::state_folder("aui")?;
    if let Some(above) = folder.parent() {
        fs::create_dir_all(above).map_err(failed_to("keep state"))?;
    }
    private::create_folder(&folder)
        .and_then(|()| private::hide_folder(&folder))
        .map_err(|error| {
            let message = format!("cannot use '{}': {error}", folder.display());
            Failure::new(Code::Internal, message)
        })?;
    Ok(folder)
}

pub fn folder_for(what: &str) -> Result<PathBuf, Failure> {
    let folder = folder()?.join(what);
    private::create_folder(&folder).map_err(failed_to("keep state"))?;
    Ok(folder)
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Failure> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| {
            let message = format!("'{}' cannot be read: {error}", path.display());
            Failure::new(Code::Internal, message)
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed_to("read state")(error)),
    }
}

pub fn write(path: &Path, value: &impl Serialize) -> Result<(), Failure> {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    let beside = path.with_extension(format!("{}.new", std::process::id()));
    private::replace(path, &beside, &bytes).map_err(failed_to("keep state"))
}

pub fn lock(path: &Path) -> Result<File, Failure> {
    let file = private::open(path, File::options().write(true));
    let file = file.map_err(failed_to("keep state"))?;
    file.lock().map_err(failed_to("keep state"))?;
    Ok(file)
}

pub fn forget_old(folder: &Path) {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    for file in files {
        let changed = file.metadata().and_then(|data| data.modified());
        let age = changed.ok().and_then(|changed| changed.elapsed().ok());
        if age.is_some_and(|age| age > KEPT) {
            let _ = fs::remove_file(file.path());
        }
    }
}

pub struct Open {
    path: PathBuf,
    pub session: Session,
    _lock: File,
}

impl Open {
    pub fn new(id: &str) -> Result<Self, Failure> {
        let folder = folder_for("sessions")?;
        let lock = lock(&folder.join(format!("{id}.lock")))?;
        let path = folder.join(format!("{id}.json"));
        let session = read(&path).ok().flatten().unwrap_or_default();
        Ok(Self {
            path,
            session,
            _lock: lock,
        })
    }

    pub fn save(&self) -> Result<(), Failure> {
        write(&self.path, &self.session)
    }

    pub fn target(&self) -> Result<Target, Failure> {
        self.session.target.clone().ok_or_else(|| {
            let message = "this session has no target yet";
            Failure::new(Code::ChooseTarget, message).next("aui targets")
        })
    }
}
