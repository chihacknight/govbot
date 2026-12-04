#!/bin/sh
# The Visual C++ runtime DLLs govbot's Windows programs need, shipped next to them
# ("app-local" deployment of Microsoft's Visual C++ redistributable files), so nothing has
# to be installed first. ONNX Runtime (govbot tag's embeddings) is only published built
# against the DLL runtime, so a static runtime isn't an option.
#
#   sh scripts/windows-vc-runtime.sh <out-dir> <program.exe>...
#
# Copies the DLLs from this machine's Visual Studio into <out-dir> (skipped when <out-dir>
# is "-"), then checks with dumpbin that each program needs no Visual C++ runtime DLL
# beyond them. Run from Git Bash on a Windows machine with Visual Studio (windows-latest).
set -eu

# Keep in step with apps/desktop/src-tauri/tauri.windows.conf.json and VC_RUNTIME in
# apps/desktop/src-tauri/src/lib.rs.
DLLS="vcruntime140.dll vcruntime140_1.dll msvcp140.dll msvcp140_1.dll"

out=$1
shift

vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
vs=$(cygpath -u "$("$vswhere" -latest -products '*' -property installationPath | tr -d '\r')")
crt=$(ls -d "$vs"/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT | sort -V | tail -1)
dumpbin=$(ls "$vs"/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe | sort -V | tail -1)

if [ "$out" != "-" ]; then
  mkdir -p "$out"
  for d in $DLLS; do
    cp "$crt/$d" "$out/$d"
  done
  echo "Copied from $crt: $DLLS"
fi

for program in "$@"; do
  # dumpbin on a missing file prints no imports, which would read as a pass.
  [ -f "$program" ] || { echo "::error::$program doesn't exist (check this runs after the build)"; exit 1; }
  need=$("$dumpbin" -nologo -dependents "$program" | tr 'A-Z' 'a-z' | tr -d '\r' |
    grep -oE '(vcruntime|msvcp|concrt|vccorlib|vcomp)[0-9a-z_]*\.dll' | sort -u || true)
  echo "$program needs: ${need:-(no Visual C++ runtime DLLs)}"
  for d in $need; do
    case " $DLLS " in
      *" $d "*) ;;
      *) echo "::error::$program needs $d, which isn't shipped (add it to DLLS in $0)"; exit 1 ;;
    esac
  done
done
