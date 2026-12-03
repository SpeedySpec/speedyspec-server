//! A translation file reader no test of this file reaches.

use std::path::Path;

use speedyspec_wp_i18n_contracts::{RawTranslations, ReadError, TranslationFileReader};

pub struct UnusedFiles;

impl TranslationFileReader for UnusedFiles {
    fn read(&self, _: &Path) -> Result<RawTranslations, ReadError> {
        unimplemented!()
    }
}
