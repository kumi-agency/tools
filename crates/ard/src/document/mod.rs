#[cfg(feature = "pdf")]
pub mod guard;
#[cfg(feature = "pdf")]
mod layout;
mod notebook;
#[cfg(feature = "pdf")]
mod pdf;

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::budget::Budget;
use crate::config::Config;
use crate::model::Error;
use crate::reader::{Reading, Span};

const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Notebook,
    Pdf,
}

impl Format {
    pub(crate) fn of(path: &Path, file: &mut (impl Read + Seek)) -> io::Result<Option<Self>> {
        if has_extension(path, "ipynb") {
            return Ok(Some(Self::Notebook));
        }
        let mut start = Vec::new();
        file.rewind()?;
        file.take(1024).read_to_end(&mut start)?;
        let is_pdf = start.starts_with(PDF_MARK)
            || has_extension(path, "pdf")
                && start.windows(PDF_MARK.len()).any(|part| part == PDF_MARK);
        Ok(is_pdf.then_some(Self::Pdf))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Notebook => "notebook",
            Self::Pdf => "pdf",
        }
    }
}

pub(crate) const PDF_MARK: &[u8] = b"%PDF-";

pub(crate) fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

pub(crate) struct Request<'a> {
    pub path: &'a Path,
    pub spans: &'a [Span],
    pub budget: Budget,
    pub config: &'a Config,
    #[cfg_attr(
        not(feature = "pdf"),
        expect(dead_code, reason = "only pages are continued")
    )]
    pub col: usize,
}

pub(crate) enum Outcome {
    Read(Box<(Reading, Budget)>),
    Plain(String),
}

pub(crate) fn read(
    format: Format,
    file: &mut (impl Read + Seek),
    request: Request,
) -> Result<Outcome, Error> {
    let failed = |error| crate::reader::cannot_read(request.path, &error);
    let is_too_large = file.seek(SeekFrom::End(0)).map_err(failed)? > MAX_BYTES;
    let mut read_all = || {
        let mut bytes = Vec::new();
        file.rewind()?;
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let limit = MAX_BYTES / (1024 * 1024);
    match format {
        Format::Notebook if is_too_large => Ok(Outcome::Plain(format!(
            "notebook of more than {limit} MB, shown as it is"
        ))),
        Format::Notebook => Ok(notebook::read(&read_all().map_err(failed)?, request)?),
        Format::Pdf if is_too_large => Err(failed(io::Error::other(format!(
            "a PDF may have up to {limit} MB"
        )))),
        #[cfg(feature = "pdf")]
        Format::Pdf => pdf::read(read_all().map_err(failed)?, request),
        #[cfg(not(feature = "pdf"))]
        Format::Pdf => Err(failed(io::Error::other(
            "this build does not read PDF files",
        ))),
    }
}
