use std::io::{self, Read};

pub fn is_fed() -> bool {
    sys::is_fed()
}

pub struct Input(sys::Input);

impl Input {
    pub fn open() -> Self {
        Self(sys::Input::open())
    }
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

pub fn honour_signal() {
    #[cfg(unix)]
    sys::honour_signal();
}

#[cfg(unix)]
mod sys {
    use std::fs::File;
    use std::io::{self, Read};
    use std::mem::ManuallyDrop;
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::FileTypeExt;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::{Duration, Instant};

    const GRACE: Duration = Duration::from_millis(300);
    const WAIT_MS: i32 = 250;

    static SIGNAL: AtomicI32 = AtomicI32::new(0);

    extern "C" fn note(signal: i32) {
        SIGNAL.store(signal, Ordering::Relaxed);
    }

    fn stdin() -> ManuallyDrop<File> {
        ManuallyDrop::new(unsafe { File::from_raw_fd(0) })
    }

    pub fn is_fed() -> bool {
        let Ok(metadata) = stdin().metadata() else {
            return false;
        };
        metadata.file_type().is_fifo() || metadata.is_file()
    }

    pub struct Input {
        file: ManuallyDrop<File>,
        deadline: Option<Instant>,
    }

    impl Input {
        pub fn open() -> Self {
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                unsafe {
                    let mut old: libc::sigaction = std::mem::zeroed();
                    let is_known = libc::sigaction(signal, std::ptr::null(), &mut old) == 0;
                    if is_known && old.sa_sigaction == libc::SIG_DFL {
                        let mut new: libc::sigaction = std::mem::zeroed();
                        new.sa_sigaction = note as extern "C" fn(i32) as libc::sighandler_t;
                        libc::sigaction(signal, &new, std::ptr::null_mut());
                    }
                }
            }
            Self {
                file: stdin(),
                deadline: None,
            }
        }
    }

    impl Read for Input {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            loop {
                if self.deadline.is_none() && SIGNAL.load(Ordering::Relaxed) != 0 {
                    self.deadline = Some(Instant::now() + GRACE);
                }
                let wait = match self.deadline {
                    None => WAIT_MS,
                    Some(deadline) => {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return Err(io::ErrorKind::TimedOut.into());
                        }
                        left.as_millis().max(1) as i32
                    }
                };
                let mut poll = libc::pollfd {
                    fd: 0,
                    events: libc::POLLIN,
                    revents: 0,
                };
                match unsafe { libc::poll(&mut poll, 1, wait) } {
                    0 => continue,
                    -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {
                        continue;
                    }
                    _ => return self.file.read(buffer),
                }
            }
        }
    }

    pub fn honour_signal() {
        let signal = SIGNAL.load(Ordering::Relaxed);
        if signal != 0 {
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::io::{self, Read, StdinLock};

    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};

    pub fn is_fed() -> bool {
        let kind = unsafe { GetFileType(GetStdHandle(STD_INPUT_HANDLE)) };
        kind == FILE_TYPE_PIPE || kind == FILE_TYPE_DISK
    }

    pub struct Input(StdinLock<'static>);

    impl Input {
        pub fn open() -> Self {
            Self(io::stdin().lock())
        }
    }

    impl Read for Input {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }
}
