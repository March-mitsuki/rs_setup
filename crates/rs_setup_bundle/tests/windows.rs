//! Signs a real program with a certificate made for the test.
#![cfg(windows)]

mod common;

use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use common::*;
use rs_setup_bundle::windows_setup;

fn powershell(script: &str) -> io::Result<String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        // PowerShell 7 sets this for its own modules, which this one cannot load.
        .env_remove("PSModulePath")
        .output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(io::Error::other(error));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `NotTrusted` or `UnknownError` mean that only the certificate is unknown.
fn status(path: &Path) -> String {
    let path = path.display();
    powershell(&format!("(Get-AuthenticodeSignature '{path}').Status")).unwrap()
}

#[test]
fn a_signed_setup_can_be_installed() {
    let certificate = powershell(
        "(New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=rs_setup test' \
         -CertStoreLocation Cert:\\CurrentUser\\My).Thumbprint",
    )
    .unwrap();
    let machine = Machine::new();
    let mut bundle = machine.bundle();
    bundle.installer = std::env::current_exe().unwrap();
    let result = windows_setup(&bundle, &mut |_, path| {
        if path.is_dir() {
            return Ok(());
        }
        let path = path.display();
        let signed = powershell(&format!(
            "$c = Get-Item Cert:\\CurrentUser\\My\\{certificate}; \
             (Set-AuthenticodeSignature '{path}' $c -HashAlgorithm SHA256).SignerCertificate.Thumbprint"
        ))?;
        assert_eq!(signed, certificate);
        Ok(())
    });
    let removed = powershell(&format!(
        "Remove-Item Cert:\\CurrentUser\\My\\{certificate}"
    ));
    result.unwrap();
    removed.unwrap();

    let intact = ["NotTrusted", "UnknownError", "Valid"];
    let status_now = status(&bundle.output);
    assert!(intact.contains(&&*status_now), "{status_now}");
    machine.install(&bundle.output).unwrap();
    machine.assert_installed();

    // The signature covers the payload.
    let mut setup = fs::read(&bundle.output).unwrap();
    let program = fs::metadata(&bundle.installer).unwrap().len() as usize;
    setup[program + 1000] ^= 1;
    fs::write(&bundle.output, setup).unwrap();
    assert_eq!(status(&bundle.output), "HashMismatch");
}
