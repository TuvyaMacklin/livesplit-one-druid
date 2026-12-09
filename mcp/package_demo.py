"""Package the current clean release build as a standalone macOS MCP demo."""
from pathlib import Path
import hashlib
import json
import plistlib
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / 'target/LiveSplit MCP Demo.app'
BINARY = ROOT / 'target/release/livesplit-one'
revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
assert not subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT, text=True), 'Commit source changes before packaging'
version = subprocess.check_output([str(BINARY), '--version'], text=True).strip()
assert revision[:12] in version and '-dirty' not in version, 'Build this exact clean commit before packaging'
assert not APP.exists(), 'Move the previous target demo bundle aside before rebuilding'
subprocess.run(['osacompile', '-o', str(APP), str(ROOT / 'mcp/launch_demo.applescript')], check=True)
shutil.copy2(BINARY, APP / 'Contents/MacOS/LiveSplitOne')
assert hashlib.sha256(BINARY.read_bytes()).digest() == hashlib.sha256((APP / 'Contents/MacOS/LiveSplitOne').read_bytes()).digest()
resources = APP / 'Contents/Resources'
shutil.copytree(ROOT / 'mcp', resources / 'mcp', ignore=shutil.ignore_patterns('__pycache__'))
shutil.copyfile(ROOT / 'mcp/demo_route.lss', resources / 'Demo route.lss')
installed = Path.home() / 'Applications/LiveSplit MCP Demo.app'
config = {'mcpServers': {'livesplit-demo': {'command': 'python3', 'args': [
    str(installed / 'Contents/Resources/mcp/timer_mcp.py'), '--app', str(installed), '--port', '16835'
]}}}
(resources / 'mcp-client.json').write_text(json.dumps(config, indent=2) + '\n')
(resources / 'TESTING.txt').write_text('''LiveSplit MCP Demo

Open this app to use the disposable route. The MCP control port is 16835.
Normal user/root timer configuration is blocked; the main timer is unchanged.
The usual macOS administrator authentication may appear when opening the app.
MCP's launch_timer opens this same launcher, preserving demo isolation.

The bundled mcp-client.json contains an example MCP client configuration.
It points to the bridge bundled with the installed demo in ~/Applications.
The four tools are launch_timer, save_attempt, load_attempt, and close_timer.
Save pauses; load requires idle and restores paused; close refuses unsaved work.
Start/Resume are manual controls. Save As refuses another existing document.

Demo route and launch log: ~/Library/Application Support/LiveSplit MCP Demo/
''')
plist = APP / 'Contents/Info.plist'
info = plistlib.loads(plist.read_bytes())
info.update(CFBundleIdentifier='org.livesplit.one.mcp-demo', CFBundleName='LiveSplit MCP Demo',
            CFBundleDisplayName='LiveSplit MCP Demo', CFBundleGetInfoString=version,
            CFBundleShortVersionString='0.9.1', CFBundleVersion='0.9.1', NSHighResolutionCapable=True,
            LiveSplitSourceRevision=revision, LiveSplitSourceTree=subprocess.check_output(['git', 'rev-parse', 'HEAD^{tree}'], cwd=ROOT, text=True).strip(),
            LiveSplitMCPVersion=1, LiveSplitMCPPort=16835)
icon = Path.home() / 'Applications/LiveSplit.app/Contents/Resources/LiveSplit.icns'
if icon.is_file():
    shutil.copy2(icon, resources / 'LiveSplit.icns')
    info['CFBundleIconFile'] = 'LiveSplit.icns'
    info.pop('CFBundleIconName', None)
for key in list(info):
    if key.startswith('NS') and key.endswith('UsageDescription') and key != 'NSSystemAdministrationUsageDescription':
        del info[key]
plist.write_bytes(plistlib.dumps(info))
subprocess.run(['codesign', '--force', '--deep', '--sign', '-', str(APP)], check=True)
subprocess.run(['codesign', '--verify', '--deep', '--strict', str(APP)], check=True)
assert subprocess.check_output([str(APP / 'Contents/MacOS/LiveSplitOne'), '--version'], text=True).strip() == version
print(APP)
print(version)
