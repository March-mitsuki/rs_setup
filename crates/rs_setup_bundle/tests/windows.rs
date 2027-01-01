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

/// Makes a certificate and returns its thumbprint.
///
/// It must stay out of the certificate stores. Programs for hardware tokens
/// watch those, and would offer to copy it to the developer's token.
fn create_certificate(pfx: &Path) -> String {
    let pfx = pfx.display();
    powershell(&format!(
        "$ErrorActionPreference = 'Stop'
        Add-Type -AssemblyName System.Core
        $key = New-Object Security.Cryptography.RSACng 2048
        $request = New-Object Security.Cryptography.X509Certificates.CertificateRequest `
            'CN=rs_setup test', $key, 'SHA256', `
            ([Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $usages = New-Object Security.Cryptography.OidCollection
        [void]$usages.Add('1.3.6.1.5.5.7.3.3') # Code signing
        $request.CertificateExtensions.Add((New-Object `
            Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension $usages, $true))
        $now = [DateTimeOffset]::UtcNow
        $certificate = $request.CreateSelfSigned($now.AddHours(-1), $now.AddDays(1))
        [IO.File]::WriteAllBytes('{pfx}', $certificate.Export('Pfx'))
        $certificate.Thumbprint"
    ))
    .unwrap()
}

/// Signs a program and returns the thumbprint of the certificate in it.
fn sign(path: &Path, pfx: &Path) -> io::Result<String> {
    let (path, pfx) = (path.display(), pfx.display());
    // Windows keeps the key in a file until the certificate is disposed of.
    powershell(&format!(
        "$ErrorActionPreference = 'Stop'
        $certificate = New-Object `
            Security.Cryptography.X509Certificates.X509Certificate2 '{pfx}'
        try {{
            $signed = Set-AuthenticodeSignature '{path}' $certificate -HashAlgorithm SHA256
            $signed.SignerCertificate.Thumbprint
        }} finally {{
            $certificate.Dispose()
        }}"
    ))
}

/// `NotTrusted` or `UnknownError` mean that only the certificate is unknown.
fn status(path: &Path) -> String {
    let path = path.display();
    powershell(&format!("(Get-AuthenticodeSignature '{path}').Status")).unwrap()
}

#[test]
fn a_signed_setup_can_be_installed() {
    let machine = Machine::new();
    let pfx = machine.path("test.pfx");
    let certificate = create_certificate(&pfx);
    let mut bundle = machine.bundle();
    bundle.installer = std::env::current_exe().unwrap();
    windows_setup(&bundle, &mut |_, path| {
        if !path.is_dir() {
            assert_eq!(sign(path, &pfx)?, certificate);
        }
        Ok(())
    })
    .unwrap();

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
