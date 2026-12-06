use anyhow::{Context, Result};
use hudsucker::rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// Loads (or creates) the local MITM CA in `dir`. Only `ca.crt` is ever shared
/// with the guest; `ca.key` stays 0600 on the host.
pub fn load_or_create(dir: &Path) -> Result<Issuer<'static, KeyPair>> {
    let (crt, key) = (dir.join("ca.crt"), dir.join("ca.key"));
    if !(crt.exists() && key.exists()) {
        fs::create_dir_all(dir)?;
        let kp = KeyPair::generate()?;
        let mut params = CertificateParams::new(vec![])?;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.distinguished_name = DistinguishedName::new();
        params.distinguished_name.push(DnType::CommonName, "sandbox local CA");
        fs::write(&crt, params.self_signed(&kp)?.pem())?;
        fs::write(&key, kp.serialize_pem())?;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
    }
    let kp = KeyPair::from_pem(&fs::read_to_string(&key)?).context("parsing ca.key")?;
    Issuer::from_ca_cert_pem(&fs::read_to_string(&crt)?, kp).context("parsing ca.crt")
}
