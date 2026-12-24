# Older clients use the platform key, newer ones can select a specific installer.
# GitHub may serve the same asset via its API URL or its browser download URL.
def check($key; $file):
  .platforms[$key] as $entry |
  if ($entry.signature | type) == "string" and ($entry.signature | length) > 0
     and any($assets[0][]; .name == $file and .size > 0 and
             (.url == $entry.url or .browser_download_url == $entry.url))
  then .
  else error("Expected signed \($file) for \($key)")
  end;

reduce [["x86_64", "x64"], ["aarch64", "arm64"]][] as [$arch, $label] (.;
  check("darwin-\($arch)"; "Not3-Code_macos-\($label).app.tar.gz") |
  check("darwin-\($arch)-app"; "Not3-Code_macos-\($label).app.tar.gz") |
  check("linux-\($arch)"; "Not3-Code_linux-\($label).AppImage") |
  check("linux-\($arch)-appimage"; "Not3-Code_linux-\($label).AppImage") |
  check("linux-\($arch)-deb"; "Not3-Code_linux-\($label).deb")
) |
check("windows-x86_64"; "Not3-Code_windows-x64-setup.exe") |
check("windows-x86_64-nsis"; "Not3-Code_windows-x64-setup.exe") |
true
