[CmdletBinding()]
param([switch]$EmbedOnly, [switch]$Remove)

$ErrorActionPreference = 'Stop'
# Appx and the certificate provider are built into Windows PowerShell.
if ($PSVersionTable.PSEdition -eq 'Core') {
    $winps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $argsForWindows = @('-NoProfile', '-File', $PSCommandPath)
    if ($EmbedOnly) { $argsForWindows += '-EmbedOnly' }
    if ($Remove) { $argsForWindows += '-Remove' }
    & $winps @argsForWindows
    if ($LASTEXITCODE -ne 0) { throw 'Nexus identity setup failed; see the error above.' }
    return
}

$bundle = $PSScriptRoot
$exe = Join-Path $bundle 'Nexus.exe'
$source = Join-Path $bundle 'identity'
$private = Join-Path $bundle 'data\notification-identity'
$name = 'Nexus.Personal'
$publisher = 'CN=Nexus Local Development'

function Find-SdkTool([string]$Tool) {
    $cmd = Get-Command $Tool -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = @()
    $key = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue
    if ($key.KitsRoot10) { $kits += $key.KitsRoot10 }
    $kits += (Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10')
    foreach ($kit in ($kits | Select-Object -Unique)) {
        $bin = Join-Path $kit 'bin'
        if (-not (Test-Path -LiteralPath $bin)) { continue }
        $versions = Get-ChildItem -LiteralPath $bin -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+\.\d+$' | Sort-Object { [version]$_.Name } -Descending
        foreach ($version in $versions) {
            $candidate = Join-Path $version.FullName "x64\$Tool"
            if (Test-Path -LiteralPath $candidate) { return $candidate }
        }
        $candidate = Join-Path $bin "x64\$Tool"
        if (Test-Path -LiteralPath $candidate) { return $candidate }
    }
    throw "$Tool was not found. Install the Windows 11 SDK using Visual Studio Installer (Individual components)."
}

function Invoke-Sdk([string]$Tool, [string[]]$Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $Tool) failed ($LASTEXITCODE)." }
}

function Embed-Identity {
    if (-not (Test-Path -LiteralPath $exe)) { throw "Nexus.exe not found: $exe" }
    $mt = Find-SdkTool 'mt.exe'
    $xmlFile = Join-Path ([IO.Path]::GetTempPath()) ("Nexus-" + [guid]::NewGuid().ToString('N') + '.manifest')
    try {
        # Replace the existing resource instead of linking a second manifest.
        # This retains GPUI's DPI, heap, Common Controls and privilege settings.
        Invoke-Sdk $mt @('-nologo', "-inputresource:$exe;#1", "-out:$xmlFile")
        $xml = New-Object System.Xml.XmlDocument
        $xml.PreserveWhitespace = $true
        $xml.Load($xmlFile)
        $root = $xml.DocumentElement
        $identity = $xml.SelectSingleNode("/*[local-name()='assembly']/*[local-name()='assemblyIdentity']")
        if (-not $identity) {
            $identity = $xml.CreateElement('assemblyIdentity', 'urn:schemas-microsoft-com:asm.v1')
            $identity.SetAttribute('name', 'Nexus.Personal')
            $identity.SetAttribute('version', '1.0.0.0')
            $identity.SetAttribute('type', 'win32')
            [void]$root.PrependChild($identity)
        }
        $msix = $xml.SelectSingleNode("/*[local-name()='assembly']/*[local-name()='msix']")
        if (-not $msix) {
            $msix = $xml.CreateElement('msix', 'urn:schemas-microsoft-com:msix.v1')
            [void]$root.AppendChild($msix)
        }
        $msix.SetAttribute('publisher', $publisher)
        $msix.SetAttribute('packageName', $name)
        $msix.SetAttribute('applicationId', 'Nexus')
        $xml.Save($xmlFile)
        Invoke-Sdk $mt @('-nologo', '-manifest', $xmlFile, "-outputresource:$exe;#1")
    } finally { Remove-Item -LiteralPath $xmlFile -ErrorAction SilentlyContinue }
}

if ($EmbedOnly) {
    Embed-Identity
    return
}

if ($Remove) {
    Get-AppxPackage -Name $name | Where-Object Publisher -eq $publisher | Remove-AppxPackage
    Write-Host 'Nexus notification identity removed. Its configuration and signing certificate are retained.'
    return
}

if (-not (Test-Path -LiteralPath $exe)) { throw "Build Nexus first: $exe" }
$manifest = Join-Path $source 'AppxManifest.xml'
if (-not (Test-Path -LiteralPath $manifest)) { throw 'Missing Nexus identity manifest. Re-run Build.ps1.' }
$existing = @(Get-AppxPackage -Name $name | Where-Object Publisher -eq $publisher)
if ($existing.Count -gt 0) {
    Write-Host 'Nexus identity is already registered. Restart Nexus to obtain notification permission.'
    Write-Host 'If Nexus was moved, exit it, run this script with -Remove and register again.'
    return
}

$makeappx = Find-SdkTool 'makeappx.exe'
$signtool = Find-SdkTool 'signtool.exe'
New-Item -ItemType Directory -Path $private -Force | Out-Null
$thumbFile = Join-Path $private 'certificate-thumbprint.txt'
$cert = $null
if (Test-Path -LiteralPath $thumbFile) {
    $thumb = (Get-Content -LiteralPath $thumbFile -Raw).Trim()
    if ($thumb -match '^[A-Fa-f0-9]{40}$') {
        $cert = Get-Item "Cert:\CurrentUser\My\$thumb" -ErrorAction SilentlyContinue
        if ($cert -and ($cert.Subject -ne $publisher -or -not $cert.HasPrivateKey -or $cert.NotAfter -le (Get-Date))) { $cert = $null }
    }
}
if (-not $cert) {
    # Generate a dedicated local code-signing key. Never reuse the upstream
    # PixelPerch certificate, export the private key, or trust a root CA.
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $publisher -CertStoreLocation 'Cert:\CurrentUser\My' -KeyExportPolicy NonExportable -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(5)
    Set-Content -LiteralPath $thumbFile -Value $cert.Thumbprint -Encoding Ascii
}
$cer = Join-Path $private 'Nexus-public.cer'
Export-Certificate -Cert $cert -FilePath $cer -Force | Out-Null
$package = Join-Path $private 'Nexus.msix'
Invoke-Sdk $makeappx @('pack', '/o', '/nv', '/d', $source, '/p', $package)
Invoke-Sdk $signtool @('sign', '/fd', 'SHA256', '/s', 'My', '/sha1', $cert.Thumbprint, $package)

# MSIX on some Windows builds requires the exact public leaf certificate in
# LocalMachine\TrustedPeople. This is NOT a root trust or a signature bypass.
if (-not (Test-Path "Cert:\LocalMachine\TrustedPeople\$($cert.Thumbprint)")) {
    Write-Host "Windows must trust the locally generated Nexus signing certificate ($($cert.Thumbprint))."
    Write-Host 'Approve the administrator prompt to add only this public certificate to Trusted People.'
    $certutil = Join-Path $env:SystemRoot 'System32\certutil.exe'
    $result = Start-Process -FilePath $certutil -ArgumentList "-addstore TrustedPeople `"$cer`"" -Verb RunAs -Wait -PassThru
    if ($result.ExitCode -ne 0 -or -not (Test-Path "Cert:\LocalMachine\TrustedPeople\$($cert.Thumbprint)")) { throw 'The Nexus certificate was not trusted.' }
}
Add-AppxPackage -Path $package -ExternalLocation $bundle
if (-not (Get-AppxPackage -Name $name | Where-Object Publisher -eq $publisher)) { throw 'Nexus identity registration could not be verified.' }
Write-Host 'Nexus notification identity registered. Restart Nexus and allow Windows notification access.'
