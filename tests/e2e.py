"""Real Git/GnuPG smoke test. No access to the user's keyring or Git configuration."""
import concurrent.futures
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

windows = os.name == "nt"
binary = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/signrelay" + (".exe" if windows else "")).resolve()
gpg = Path(os.environ.get("TEST_GPG") or shutil.which("gpg") or r"C:\Program Files\Git\usr\bin\gpg.exe")
msys = (gpg.parent / "msys-2.0.dll").exists()
pw = " utf8-测试 !'\"$ ".encode()
backend = os.getenv("TEST_BACKEND", "dpapi" if windows else "memory")


def run(*args, data=b"", ok=True, timeout=30):
    p = subprocess.run(args, input=data, cwd=repo, env=env, capture_output=True, timeout=timeout)
    assert pw not in p.stdout + p.stderr, "password disclosed"
    if ok != (p.returncode == 0):
        raise AssertionError((args, p.returncode, p.stdout[:800], p.stderr[:1000]))
    return p.stdout


def cli(*args, **kw):
    return json.loads(run(exe, *args, "--json", **kw))


def git(*args, **kw):
    return run("git", *args, **kw)


def commit(name, **kw):
    return git("commit", "--allow-empty", "-m", name, **kw)


def exercise():
    state = base/"state"
    check = cli("install","--check")["data"]
    assert not check["managed"] and not state.exists()
    if not windows:
        env["SHELL"] = "/bin/bash"
        installed = base/".local/bin/signrelay"
        assert Path(check["executable"]) == installed
        profile = base/".bashrc"
        profile.write_bytes(b"# previous")
        assert cli("install")["data"]["installed"]
        assert profile.read_bytes() == b"# previous"
        assert cli("install","--configure-shell")["data"]["path_changed"]
        assert not cli("install","--configure-shell")["data"]["path_changed"]
        assert profile.read_bytes().count(b"SignRelay PATH begin") == 1
        run("bash", "-c", 'source ~/.bashrc && source ~/.bashrc && signrelay --version')
        profile.write_bytes(profile.read_bytes()+b"\n# later\n")
    git("init", "-q")
    git("config", "user.name", "SignRelay Test")
    git("config", "user.email", "ci@example.invalid")
    git("config", "commit.gpgsign", "false")
    git("config", "gpg.program", "unused")
    config = repo / ".git/config"
    original = config.read_bytes()
    assert cli("status", "--unknown", ok=False)["error"]["code"] == "INVALID_INPUT"
    run(exe, "--status-fd=2", "-bsau", "--output", ok=False)
    run(exe, "--status-fd=2", "-bsau", "0"*40, ok=False)
    run(gpg, "--batch", "--pinentry-mode", "loopback", "--passphrase-fd", "0",
        "--quick-gen-key", "CI <ci@example.invalid>", "ed25519", "sign", "1d", data=pw+b"\n")
    assert cli("init", ok=False)["error"]["code"] == "INVALID_INPUT"
    args = ["enable", "--password-stdin", "--non-interactive", "--gpg-path", str(gpg), "--backend", backend]
    assert cli(*args, data=b"incorrect\n", ok=False)["error"]["code"] == "GPG"
    assert config.read_bytes() == original
    result = cli(*args, data=pw+b"\r\n")["data"]
    if not windows:
        assert Path(git("config","gpg.openpgp.program").decode().strip()) == installed
    print("enable", result, flush=True)
    key = result["fingerprint"]
    assert result["backend"] == backend
    assert cli("keys")["data"]["keys"][0]["fingerprint"] == key
    assert git("config", "--bool", "commit.gpgsign").strip() == b"true"
    assert cli("status")["data"]["credential_available"]
    assert cli("doctor")["data"]["enabled"]
    assert cli("test")["data"]["verified"]
    managed = config.read_bytes()
    registration, = state.glob(f"*-{key}.json")
    previous = registration.read_bytes()
    assert cli("enable","--non-interactive",ok=False)["error"]["code"] == "LOCKED"
    assert cli("enable","--password-stdin",ok=False)["error"]["code"] == "INVALID_INPUT"
    assert cli("enable","--password-stdin",data=b"wrong\n",ok=False)["error"]["code"] == "GPG"
    assert config.read_bytes() == managed and registration.read_bytes() == previous
    commit("signed")
    git("verify-commit", "HEAD")
    git("tag", "-s", "release", "-m", "release")
    git("verify-tag", "release")
    assert b"G" in git("log", "-1", "--format=%G?")
    raw = b"\n\x00a\r\n"+bytes(range(256))*500
    sig = run(exe, "sign", data=raw)
    (repo/"test.sig").write_bytes(sig)
    run(gpg, "--batch", "--verify", "test.sig", "-", data=raw)
    run(gpg, "--batch", "--verify", "test.sig", "-", data=raw+b"!", ok=False)
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        assert all(pool.map(lambda _:cli("test")["ok"], range(4)))
    cli("lock")
    head = git("rev-parse","HEAD")
    begin = time.monotonic()
    commit("blocked", ok=False, timeout=6)
    assert time.monotonic()-begin < 6
    assert git("rev-parse","HEAD") == head
    git("verify-commit", "HEAD")
    cli("unlock", "--password-stdin", data=pw+b"\n")
    commit("again")
    cli("disable")
    assert config.read_bytes() == original
    assert cli("enable","--key",key,"--non-interactive",ok=False)["error"]["code"] == "LOCKED"
    assert config.read_bytes() == original
    cli("enable", "--key", key, "--password-stdin", data=pw)
    assert cli("enable","--password-stdin",data=pw)["data"]["backend"] == backend
    assert config.read_bytes().count(b"# SignRelay begin") == 1
    git("config", "user.name", "Changed")
    cli("disable")
    assert git("config", "user.name").strip() == b"Changed"
    assert git("config", "commit.gpgsign").strip() == b"false"
    assert git("config", "gpg.program").strip() == b"unused"
    assert cli("enable","--global","--key",key,"--non-interactive",ok=False)["error"]["code"] == "LOCKED"
    assert not (base/"global").exists()
    cli("enable", "--global", "--key", key, "--password-stdin", data=pw)
    assert cli("status","--global")["data"]["enabled"]
    cli("disable","--global")
    assert not (base/"global").exists()
    cli("enable", "--backend", "memory", "--password-stdin", data=pw+b"\n")
    assert cli("agent", "status")["data"]["running"]
    run(gpg.with_name("gpgconf"+gpg.suffix), "--kill", "gpg-agent")
    commit("agent")
    cli("agent","stop")
    commit("stopped", ok=False, timeout=6)
    cli("agent","start","--password-stdin",data=pw)
    cli("test")
    # An unclosed input stream must not hang a client.
    with subprocess.Popen([exe,"sign","--timeout","1"],cwd=repo,env=env,
                          stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as child:
        assert child.wait(timeout=5) == 7
    # Crash recovery in this run's private memory agent.
    marker, = (base/"state").glob("*.pid")
    pid = json.loads(marker.read_text())
    os.kill(pid, signal.SIGTERM if windows else signal.SIGKILL)
    time.sleep(.4)
    commit("crashed",ok=False,timeout=6)
    cli("unlock","--password-stdin",data=pw)
    cli("test")
    managed = config.read_bytes()
    edited = managed.replace(b"# SignRelay begin",b"# manual change")
    config.write_bytes(edited)
    assert cli("disable",ok=False)["error"]["code"] == "CONFLICT"
    assert config.read_bytes() == edited
    config.write_bytes(managed)
    for path in (base/"state").glob("*"):
        if path.is_file() and path.suffix != ".running":
            assert pw not in path.read_bytes()
    if windows:
        assert not cli("uninstall","--purge")["data"]["installation_removed"]
    else:
        run(installed,"uninstall","--purge")
        assert not installed.exists()
        assert profile.read_bytes() == b"# previous\n# later\n"
    assert not list((base/"state").glob("*.sealed"))
    assert not list((base/"state").glob("*.pid"))
    assert not list((base/"state").glob("*.scope"))
    print("OK", backend, gpg, flush=True)


with tempfile.TemporaryDirectory(prefix="sr-", ignore_cleanup_errors=True) as folder:
    base = Path(folder).resolve()
    repo = base/"test repo"
    repo.mkdir()
    exe = repo/("relay test"+binary.suffix)
    shutil.copy2(binary, exe)
    home = base/"gpg"
    home.mkdir(mode=0o700)
    gnupg = str(home)
    if msys:
        gnupg = "/"+gnupg[0].lower()+home.as_posix()[2:]
    env = {k:v for k,v in os.environ.items() if not k.startswith(("GIT_","GPG_")) and k not in ("DISPLAY","WAYLAND_DISPLAY")}
    env.update(HOME=str(base), GNUPGHOME=gnupg, SIGNRELAY_HOME=str(base/"state"),
               GIT_CONFIG_GLOBAL=str(base/"global"), GIT_CONFIG_NOSYSTEM="1",
               GIT_TERMINAL_PROMPT="0")
    try:
        exercise()
    finally:
        subprocess.run([exe,"uninstall","--purge"],cwd=repo,env=env,capture_output=True,timeout=20)
        subprocess.run([gpg.with_name("gpgconf"+gpg.suffix),"--kill","gpg-agent"],cwd=repo,env=env,capture_output=True,timeout=10)
