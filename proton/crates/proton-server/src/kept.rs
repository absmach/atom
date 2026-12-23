//! What takes long to work out, kept for as long as what it is made of is the
//! same.

use std::sync::{Arc, Mutex};

pub struct Kept<T>(Mutex<Option<(u64, Arc<T>)>>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Kept<T> {
    /// What `make` gives for this `version` of what it reads. Whoever asks
    /// meanwhile waits for the same answer.
    pub fn get(&self, version: u64, make: impl FnOnce() -> T) -> Arc<T> {
        let made = self.try_get(version, || Ok::<_, std::convert::Infallible>(make()));
        made.unwrap_or_else(|never| match never {})
    }

    /// [`Kept::get`] of what may fail, which is not kept.
    pub fn try_get<E>(
        &self,
        version: u64,
        make: impl FnOnce() -> Result<T, E>,
    ) -> Result<Arc<T>, E> {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match &*kept {
            Some((v, answer)) if *v == version => Ok(answer.clone()),
            _ => {
                let answer = Arc::new(make()?);
                *kept = Some((version, answer.clone()));
                Ok(answer)
            }
        }
    }
}
