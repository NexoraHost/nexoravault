//! Plätze für aufwendige Vorgänge (Export, Import): begrenzt insgesamt und je Benutzer.
//! Der Platz wird frei, sobald der [`Slot`] verschwindet – auch bei Abbruch oder Fehler.

use std::sync::{Mutex, MutexGuard};

pub struct Slots {
    total: usize,
    per_user: usize,
    active: Mutex<Vec<String>>,
}

pub struct Slot {
    of: &'static Slots,
    user: String,
}

#[derive(Debug, PartialEq)]
pub enum Full {
    /// Dieser Benutzer hat seine Plätze schon belegt
    User,
    /// Alle Plätze der Installation sind belegt
    All,
}

impl Slots {
    pub const fn new(total: usize, per_user: usize) -> Self {
        Self { total, per_user, active: Mutex::new(Vec::new()) }
    }

    fn active(&self) -> MutexGuard<'_, Vec<String>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn take(&'static self, user: &str) -> Result<Slot, Full> {
        let mut active = self.active();
        if active.iter().filter(|u| *u == user).count() >= self.per_user {
            return Err(Full::User);
        }
        if active.len() >= self.total {
            return Err(Full::All);
        }
        active.push(user.to_string());
        Ok(Slot { of: self, user: user.to_string() })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut active = self.of.active();
        if let Some(i) = active.iter().position(|u| *u == self.user) {
            active.swap_remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaetze_werden_wieder_frei() {
        static S: Slots = Slots::new(2, 1);
        let a = S.take("a").unwrap();
        assert_eq!(S.take("a").err(), Some(Full::User));
        let _b = S.take("b").unwrap();
        assert_eq!(S.take("c").err(), Some(Full::All));
        drop(a);
        assert!(S.take("c").is_ok());
    }
}
