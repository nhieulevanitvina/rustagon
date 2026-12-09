//! mkcert-style local SSL: a private Root CA (trusted once in Windows) + one
//! certificate covering every *.test domain, re-issued when sites change.

use anyhow::{Context, Result};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, SanType,
};
use std::path::{Path, PathBuf};
use time::{Duration, OffsetDateTime};

pub struct SslFiles {
    pub ca_cert: PathBuf,
    pub ca_key: PathBuf,
    pub cert: PathBuf,
    pub key: PathBuf,
    pub names: PathBuf,
}

pub fn files(ssl_dir: &Path) -> SslFiles {
    SslFiles {
        ca_cert: ssl_dir.join("rustagon-rootCA.crt"),
        ca_key: ssl_dir.join("rustagon-rootCA.key"),
        cert: ssl_dir.join("rustagon.crt"),
        key: ssl_dir.join("rustagon.key"),
        names: ssl_dir.join("rustagon.names"),
    }
}

fn ca_params() -> Result<CertificateParams> {
    let mut p = CertificateParams::new(Vec::<String>::new())?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Rustagon Local Development CA");
    dn.push(DnType::OrganizationName, "Rustagon");
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::days(1);
    p.not_after = now + Duration::days(3650);
    Ok(p)
}

/// Create the Root CA if missing. Returns true when newly created (needs trusting).
pub fn ensure_ca(ssl_dir: &Path) -> Result<bool> {
    let f = files(ssl_dir);
    if f.ca_cert.exists() && f.ca_key.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(ssl_dir)?;
    let key = KeyPair::generate()?;
    let cert = ca_params()?.self_signed(&key)?;
    std::fs::write(&f.ca_cert, cert.pem())?;
    std::fs::write(&f.ca_key, key.serialize_pem())?;
    let _ = std::fs::remove_file(&f.names); // force re-issuing the site cert
    crate::info!("Created Root CA: {}", f.ca_cert.display());
    Ok(true)
}

/// (Re)issue the certificate when the domain list changes.
pub fn ensure_site_cert(ssl_dir: &Path, domains: &[String]) -> Result<()> {
    ensure_ca(ssl_dir)?;
    let f = files(ssl_dir);
    let mut all: Vec<String> = vec!["localhost".into()];
    for d in domains {
        all.push(d.clone());
        all.push(format!("*.{d}"));
    }
    all.sort();
    all.dedup();
    let sig = all.join("\n");
    if f.cert.exists() && f.key.exists() && std::fs::read_to_string(&f.names).ok().as_deref() == Some(sig.as_str()) {
        return Ok(());
    }
    let ca_key = KeyPair::from_pem(&std::fs::read_to_string(&f.ca_key)?).context("rootCA.key is corrupted")?;
    let issuer = Issuer::new(ca_params()?, &ca_key);

    let mut p = CertificateParams::new(all.clone())?;
    p.subject_alt_names.push(SanType::IpAddress("127.0.0.1".parse()?));
    p.distinguished_name = DistinguishedName::new();
    p.distinguished_name.push(DnType::CommonName, "Rustagon local sites");
    p.is_ca = IsCa::ExplicitNoCa;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::days(1);
    p.not_after = now + Duration::days(800); // < 825 days (Apple/Chrome limit)
    let key = KeyPair::generate()?;
    let cert = p.signed_by(&key, &issuer)?;
    // fullchain: cert + CA
    let ca_pem = std::fs::read_to_string(&f.ca_cert)?;
    std::fs::write(&f.cert, format!("{}{}", cert.pem(), ca_pem))?;
    std::fs::write(&f.key, key.serialize_pem())?;
    std::fs::write(&f.names, sig)?;
    crate::info!("Issued SSL certificate for {} domain(s)", domains.len() + 1);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issue_cert() {
        let dir = std::env::temp_dir().join(format!("rgn-ssl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ensure_ca(&dir).unwrap());
        assert!(!ensure_ca(&dir).unwrap());
        ensure_site_cert(&dir, &["blog.test".into(), "erp.test".into()]).unwrap();
        let f = files(&dir);
        let pem = std::fs::read_to_string(&f.cert).unwrap();
        assert_eq!(pem.matches("BEGIN CERTIFICATE").count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
