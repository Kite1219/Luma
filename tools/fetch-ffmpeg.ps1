function Get-PackageDigest($file) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($file)
    try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $sha.Dispose() }
}
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$dir = $env:LUMA_TOOLS
if (!$dir) { $dir = $PSScriptRoot }
$out = Join-Path $dir 'ffmpeg.exe'
if (Test-Path -LiteralPath $out) { return }
$id = [guid]::NewGuid().ToString()
$wheel = Join-Path $dir "$id.whl"
$tmp = Join-Path $dir "$id.tmp"
$ProgressPreference = 'SilentlyContinue'
try {
    Invoke-WebRequest -UseBasicParsing -TimeoutSec 180 -OutFile $wheel -Uri 'https://files.pythonhosted.org/packages/d9/07/73b19acba7237928a8199c5526d9370b842bf51db457c4cbe835d7d2b9cd/imageio_ffmpeg-0.8.2-py3-none-win_amd64.whl'
    if ((Get-PackageDigest $wheel) -ne 'c5d528e1daa9c17c71d7a600c31e1a0983ca739a20dd014159b2b7431b0b1ea7') { throw 'Package checksum mismatch' }
    $zip = [IO.Compression.ZipFile]::OpenRead($wheel)
    try {
        $entry = $zip.Entries | Where-Object Name -like 'ffmpeg*.exe' | Select-Object -First 1
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $tmp)
    } finally { $zip.Dispose() }
    if ((Get-PackageDigest $tmp) -ne '3256173F3F8BFFD7DF12227C68ADF68025EDB1832273A9530688A7BB1ED8EDEC') { throw 'Binary checksum mismatch' }
    [IO.File]::Move($tmp, $out)
} finally {
    Remove-Item -LiteralPath $wheel,$tmp -ErrorAction SilentlyContinue
}
Write-Output "FFmpeg ready"
