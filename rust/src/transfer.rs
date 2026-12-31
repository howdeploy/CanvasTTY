//! Bound downloads by the byte count and SHA-256 shipped with the application.
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

pub fn client(timeout: Duration, body_timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(timeout))
        .timeout_recv_body(Some(body_timeout))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

#[derive(Default)]
pub(crate) struct Progress {
    pub received: AtomicU64,
    pub stop: AtomicBool,
}
pub fn verify(
    mut source: impl Read,
    mut dest: impl Write,
    expected: u64,
    digest: &str,
    p: &Progress,
) -> io::Result<()> {
    let mut sum = Sha256::new();
    let mut total = 0;
    let mut bytes = [0; 64 * 1024];
    loop {
        if p.stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = source.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
        sum.update(&bytes[..n]);
        dest.write_all(&bytes[..n])?;
        p.received.fetch_add(n as u64, Ordering::Release);
    }
    if p.stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if total != expected || hex::encode(sum.finalize()) != digest {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_during_the_final_read_wins_over_success() {
        struct Stop<'a>(&'a Progress);
        impl Read for Stop<'_> {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0.stop.store(true, Ordering::Release);
                Ok(0)
            }
        }
        let progress = Progress::default();
        assert_eq!(
            verify(
                Stop(&progress),
                io::sink(),
                0,
                &hex::encode(Sha256::digest([])),
                &progress
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
    }
    #[test]
    fn download_verifies_length_digest_and_cancellation_before_publishing() {
        let data = b"fixture model";
        let digest = hex::encode(Sha256::digest(data));
        let p = Progress::default();
        let n = data.len() as u64;
        let mut output = vec![];
        verify(&data[..], &mut output, n, &digest, &p).unwrap();
        assert_eq!(data, &output[..]);
        assert_eq!(p.received.load(Ordering::Acquire), n);
        for (count, sum) in [(n - 1, &digest[..]), (n + 1, &digest[..]), (n, "wrong")] {
            assert!(verify(&data[..], io::sink(), count, sum, &p).is_err());
        }
        p.stop.store(true, Ordering::Release);
        assert_eq!(
            verify(&data[..], io::sink(), n, &digest, &p)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
}
