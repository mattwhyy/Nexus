$ErrorActionPreference = 'Stop'
Write-Host 'Use a Groq FREE plan key. Do not add a payment method or upgrade to Developer.'
Write-Host 'Create a key at https://console.groq.com/keys and check your plan at https://console.groq.com/settings/billing.'
if ((Read-Host 'Confirm this is a Free plan account (type FREE)') -cne 'FREE') { return }
$key = Read-Host 'Paste your Groq API key (hidden)' -AsSecureString
$ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($key)
try {
    if ([Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr) -notmatch '^gsk_[A-Za-z0-9_-]+$') { throw 'Invalid Groq key format.' }
} finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr) }
$dir = Join-Path $env:LOCALAPPDATA 'Nexus\assistant-auth'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$encrypted = ConvertFrom-SecureString -SecureString $key
[IO.File]::WriteAllText((Join-Path $dir 'groq-key.dpapi'), $encrypted, [Text.UTF8Encoding]::new($false))
$key.Dispose()
Write-Host 'Key encrypted for this Windows account. Return to Nexus and select Refresh.'
