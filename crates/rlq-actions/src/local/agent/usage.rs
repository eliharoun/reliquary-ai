//! Owner-only aggregate accounting. Project interrupted transfers just as
//! admission would, without settling them or exposing any job identities.
use super::*;

fn today() -> i64 {
    Timestamp::now().as_second().div_euclid(86400)
}

fn report(ledger: &Ledger, day: i64) -> Result<Value> {
    let (reserved, total) = ledger.totals()?;
    let now = Timestamp::now();
    if ledger.day != day || now.as_second().div_euclid(86400) != day {
        return Err(Fault::Changed);
    }
    let date = jiff::tz::TimeZone::UTC.to_datetime(now).date();
    Ok(json!({
        "utc_day":date.to_string(),
        "limit_bytes":DAILY,
        "charged_bytes":ledger.spent,
        "reserved_bytes":reserved,
        "remaining_bytes":DAILY.saturating_sub(total)
    }))
}

fn stamp(local: &Directory, name: &str) -> Result<Option<Stamp>> {
    optional(local.read(name))?
        .as_ref()
        .map(Stamp::read)
        .transpose()
        .map_err(Fault::from)
}

impl Review {
    pub fn transfer_usage(home: PathBuf) -> Result<Value> {
        Self::usage_snapshot(home, || Ok(()))
    }

    fn usage_snapshot(home: PathBuf, before_recheck: impl FnOnce() -> Result<()>) -> Result<Value> {
        let home = host_path(home)?;
        let day = today();
        let unused = Ledger {
            day,
            ..Ledger::default()
        };
        let Some(local) = optional(Directory::absolute(&home))? else {
            before_recheck()?;
            if optional(Directory::absolute(&home))?.is_some() {
                return Err(Fault::Changed);
            }
            return report(&unused, day);
        };
        local.require_local_write()?;
        let Some(identity) = stamp(&local, "host.id")? else {
            if stamp(&local, "usage.json")?.is_some() {
                return Err(Fault::Damage);
            }
            before_recheck()?;
            local.require_local_write()?;
            local.verify()?;
            if stamp(&local, "usage.json")?.is_some() || stamp(&local, "host.id")?.is_some() {
                return Err(Fault::Changed);
            }
            return report(&unused, day);
        };
        let host = local.local_id(false)?;
        let lock = local.lock(host)?;
        let verify = || -> Result<()> {
            lock.verify()?;
            local.require_local_write()?;
            if Directory::absolute(&home)?.identity() != local.identity()
                || stamp(&local, "host.id")? != Some(identity)
                || local.local_id(false)? != host
            {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        verify()?;
        let observed = read_ledger(&local)?;
        before_recheck()?;
        verify()?;
        // A worker may have exited or published a signed measurement even
        // while this reader holds the accounting lock.
        if read_ledger(&local)? != observed {
            return Err(Fault::Changed);
        }
        verify()?;
        report(&observed.0, day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<(PathBuf, Directory)> {
        let root = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = Uuid::now_v7().to_string();
        let dir = Directory::absolute(&root)?.mkdir(&name)?;
        Ok((root.join(name), dir))
    }

    #[test]
    fn transfer_usage_unused_profile_and_replacements() -> Result<()> {
        let (home, local) = fixture()?;
        let absent = home.join("absent");
        let empty = Review::transfer_usage(absent.clone())?;
        assert!(!absent.exists());
        assert_eq!(empty, Review::transfer_usage(home.clone())?);
        assert!(local.entries()?.is_empty());
        assert_eq!(empty.get("remaining_bytes"), Some(&json!(DAILY)));
        let host = local.local_id(true)?;
        assert_eq!(empty, Review::transfer_usage(home.clone())?);
        assert!(stamp(&local, "usage.json")?.is_none());
        let stale = Review::usage_snapshot(home.clone(), || {
            std::fs::rename(home.join("host.id"), home.join("prior"))
                .map_err(|_| Fault::Storage)?;
            local.put_new("host.id", host.to_string().as_bytes())?;
            Ok(())
        });
        assert_eq!(stale, Err(Fault::Changed));
        let ledger = json!({"day":today(),"spent":17,"outstanding":{}}).to_string();
        local.put_new("usage.json", ledger.as_bytes())?;
        let stale = Review::usage_snapshot(home.clone(), || {
            std::fs::rename(home.join("usage.json"), home.join("old"))
                .map_err(|_| Fault::Storage)?;
            local.put_new("usage.json", ledger.as_bytes())?;
            Ok(())
        });
        assert_eq!(stale, Err(Fault::Changed));
        std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)
    }

    #[test]
    fn transfer_usage_rollover_and_excess_are_read_only() -> Result<()> {
        let (home, local) = fixture()?;
        local.local_id(true)?;
        let id = Uuid::now_v7().to_string();
        let day = today();
        let ledger = Ledger {
            day: day - 1,
            spent: 75,
            outstanding: [(id.clone(), 19)].into(),
        };
        local.put_new(
            "usage.json",
            &serde_json::to_vec(&ledger).map_err(|_| Fault::Invalid)?,
        )?;
        let prior = stamp(&local, "usage.json")?;
        let view = Review::transfer_usage(home.clone())?;
        assert_eq!(
            view,
            json!({
                "utc_day":jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date().to_string(),
                "charged_bytes":0,"reserved_bytes":19,"remaining_bytes":DAILY-19,"limit_bytes":DAILY
            })
        );
        assert!(!view.to_string().contains(&id));
        assert_eq!(prior, stamp(&local, "usage.json")?);
        let over = Ledger {
            day,
            spent: DAILY + 1,
            ..Ledger::default()
        };
        assert_eq!(report(&over, day)?.get("remaining_bytes"), Some(&json!(0)));
        assert_eq!(report(&over, day - 1), Err(Fault::Changed));
        std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)
    }

    #[test]
    fn transfer_usage_invalid_reservations_fail_closed() -> Result<()> {
        let id = Uuid::now_v7().to_string();
        for raw in [
            json!({"day":today(),"spent":0,"outstanding":{(id.clone()):0}}),
            json!({"day":today()-1,"spent":u64::MAX,"outstanding":{(id.clone()):1}}),
            json!({"day":today(),"spent":0,"outstanding":{"bad":1}}),
            json!({"day":today(),"spent":0,"outstanding":{(id.clone()):u64::MAX,(Uuid::now_v7().to_string()):1}}),
        ] {
            let (home, local) = fixture()?;
            local.put_new("usage.json", raw.to_string().as_bytes())?;
            assert_eq!(Review::transfer_usage(home.clone()), Err(Fault::Damage));
            local.local_id(true)?;
            assert_eq!(Review::transfer_usage(home.clone()), Err(Fault::Damage));
            assert!(matches!(read_ledger(&local), Err(Fault::Damage)));
            std::fs::remove_dir_all(home).map_err(|_| Fault::Storage)?;
        }
        Ok(())
    }
}
