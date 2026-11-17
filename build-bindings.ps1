$ErrorActionPreference = "Stop"
cargo build --release --manifest-path bindings\c\Cargo.toml
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force build | Out-Null
Copy-Item artifacts\release\x86rc_emu_c.dll, artifacts\release\x86rc_emu_c.dll.lib, artifacts\release\x86rc_emu_c.lib, bindings\c\include\x86rc_emu.h build -Force
Write-Output "build\x86rc_emu_c.dll"
Write-Output "build\x86rc_emu_c.dll.lib"
Write-Output "build\x86rc_emu_c.lib"
Write-Output "build\x86rc_emu.h"
