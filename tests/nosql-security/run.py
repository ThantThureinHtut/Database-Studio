#!/usr/bin/env python3
"""Run the real DataStudio adapters against disposable loopback TLS databases."""
import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
REDIS = "redis@sha256:7f7d30b7fdd09467bac58198a1f166dd69789d348d4fe859cccb20e0cf287fbe"
MONGO = "mongo@sha256:c64925bc6136f6046740ea268a9d0e6a989121bbc4bb788c944520005c368fb6"


def run(args, **kwargs):
    return subprocess.run(args, check=True, text=True, **kwargs)


def certificates(root):
    def openssl(*args):
        run(["openssl", *args], cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    for name in ("ca", "unrelated-ca"):
        openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                "-subj", "/CN=DataStudio disposable " + name,
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-keyout", name + ".key", "-out", name + ".pem")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
            "-keyout", "server.key", "-out", "server.csr")
    (root / "extensions").write_text(
        "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n"
        "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\n")
    openssl("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "2", "-extfile", "extensions", "-out", "server.pem")


def provision_files(root):
    certificates(root)
    reader = secrets.token_hex(24)
    seed = secrets.token_hex(24)
    lister = secrets.token_hex(24)
    (root / "lister-password").write_text(lister)
    (root / "reader-password").write_text(reader)
    for name in ("redis", "mongo"):
        mount = root / name
        mount.mkdir()
        shutil.copyfile(root / "ca.pem", mount / "ca.pem")
        (mount / "seed-password").write_text(seed)
    redis = root / "redis"
    for name in ("server.key", "server.pem"):
        shutil.copyfile(root / name, redis / name)
    def digest(secret):
        return hashlib.sha256(secret.encode()).hexdigest()

    (redis / "users.acl").write_text(
        "user default off\n"
        f"user fixture_reader on #{digest(reader)} ~allowed:* +type +pttl +getrange\n"
        f"user fixture_lister on #{digest(lister)} ~* +scan\n"
        f"user fixture_seed on #{digest(seed)} ~* +ping +set +info +acl|log\n")
    mongo = root / "mongo"
    (mongo / "reader-password").write_text(reader)
    (mongo / "server.pem").write_bytes((root / "server.pem").read_bytes() + (root / "server.key").read_bytes())
    shutil.copyfile(HERE / "mongo-seed.js", mongo / "seed.js")
    # Different containers run as different UIDs. Their two read-only mounts
    # are inside a mode-0700 temporary directory on the host.
    for mount in (mongo, redis):
        mount.chmod(0o755)
        for path in mount.iterdir():
            path.chmod(0o444)


def register_cleanup(stack, args, resource):
    def cleanup(error_type, _error, _traceback):
        result = subprocess.run(args, stdout=subprocess.DEVNULL)
        if result.returncode:
            message = f"Could not remove {resource} (exit {result.returncode})"
            if error_type is None:
                raise RuntimeError(message)
            print(message, file=sys.stderr)
        return False
    stack.push(cleanup)


class Container:
    def __init__(self, stack, cli, root, name, image, port, command, network):
        self.cli = cli
        self.name = "datastudio-" + name + "-" + secrets.token_hex(8)
        run([cli, "create", "--network", network, "--name", self.name,
             "--publish", f"127.0.0.1::{port}", "--mount",
             f"type=bind,src={root / name},dst=/fixture,readonly",
             image, *command], stdout=subprocess.DEVNULL)
        register_cleanup(stack, [cli, "rm", "-f", "-v", self.name], self.name)
        run([cli, "start", self.name], stdout=subprocess.DEVNULL)
        address = run([cli, "port", self.name, f"{port}/tcp"], capture_output=True).stdout.strip()
        host, assigned_port = address.rsplit(":", 1)
        if host != "127.0.0.1" or not assigned_port.isdecimal():
            raise RuntimeError("Expected a private loopback port for " + name)
        (root / (name + "-port")).write_text(assigned_port)

    def execute(self, *args):
        return run([self.cli, "exec", self.name, *args], capture_output=True, timeout=15).stdout

    def wait_ready(self, args):
        deadline = time.monotonic() + 75
        while True:
            try:
                self.execute(*args)
                return
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                state = run([self.cli, "inspect", "--format",
                             "{{.State.Status}} (exit {{.State.ExitCode}})", self.name],
                            capture_output=True).stdout.strip()
                if not state.startswith("running ") or time.monotonic() >= deadline:
                    cause = ("timed out" if isinstance(error, subprocess.TimeoutExpired)
                             else f"exited {error.returncode}")
                    raise RuntimeError(f"{self.name}: TLS readiness check {cause}; "
                                       f"container state: {state}") from None
                time.sleep(1)


def redis_cli(*args):
    # Read the synthetic bootstrap password inside the fixture. CLI arguments
    # and diagnostics never contain it.
    shell = ('export REDISCLI_AUTH="$(cat /fixture/seed-password)"; '
             'exec redis-cli -h localhost --tls --sni localhost --cacert /fixture/ca.pem --user fixture_seed -e "$@"')
    return ["sh", "-ec", shell, "redis-cli", *args]


def start_databases(stack, cli, root):
    network = "datastudio-nosql-" + secrets.token_hex(8)
    run([cli, "network", "create", network], stdout=subprocess.DEVNULL)
    register_cleanup(stack, [cli, "network", "rm", network], network)
    redis = Container(stack, cli, root, "redis", REDIS, 6379, [
        "redis-server", "--port", "0", "--tls-port", "6379", "--tls-auth-clients", "no",
        "--tls-cert-file", "/fixture/server.pem", "--tls-key-file", "/fixture/server.key",
        "--tls-ca-cert-file", "/fixture/ca.pem", "--aclfile", "/fixture/users.acl",
        "--save", "", "--appendonly", "no"], network)
    mongo = Container(stack, cli, root, "mongo", MONGO, 27017, [
        "mongod", "--bind_ip_all", "--auth", "--wiredTigerCacheSizeGB", "0.25",
        "--tlsMode", "requireTLS", "--tlsCertificateKeyFile", "/fixture/server.pem",
        "--tlsCAFile", "/fixture/ca.pem", "--tlsAllowConnectionsWithoutCertificates"], network)
    redis.wait_ready(redis_cli("PING"))
    redis.execute(*redis_cli("SET", "allowed:one", "fixture-value"))
    redis.execute(*redis_cli("SET", "private:one", "private-fixture"))
    mongosh = ["mongosh", "--quiet", "--host", "localhost", "--tls", "--tlsCAFile", "/fixture/ca.pem"]
    mongo.wait_ready([*mongosh, "--eval", "quit(db.runCommand({ping:1}).ok === 1 ? 0 : 1)"])
    mongo.execute(*mongosh, "--file", "/fixture/seed.js")
    return redis


def check_no_redis_enumeration(redis):
    # Redis records denied commands in its ACL log. Empty API results alone
    # would miss a client that sent SCAN and silently swallowed the denial.
    entries = json.loads(redis.execute(*redis_cli("--json", "ACL", "LOG", "32")))
    for entry in entries:
        if isinstance(entry, list):
            entry = dict(zip(entry[::2], entry[1::2]))
        if entry["username"] == "fixture_reader" and entry["object"] in {"scan", "keys", "randomkey"}:
            raise RuntimeError("The production Redis reader attempted key enumeration")


def enumeration_counts(redis):
    counters = {}
    for line in redis.execute(*redis_cli("--raw", "INFO", "commandstats")).splitlines():
        name, _, values = line.partition(":")
        if name in {"cmdstat_scan", "cmdstat_keys", "cmdstat_randomkey"}:
            stats = dict(field.split("=", 1) for field in values.split(","))
            counters[name] = (int(stats["calls"]), int(stats["rejected_calls"]))
    return counters


def build_tests():
    result = run(["cargo", "test", "--locked", "--release", "--bin", "datastudio",
                  "--no-run", "--message-format=json-render-diagnostics"], cwd=REPO,
                 stdout=subprocess.PIPE)
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if (message["reason"] == "compiler-artifact" and message["target"]["name"] == "datastudio"
                and message["profile"]["test"] and message.get("executable")):
            return message["executable"]
    raise RuntimeError("Cargo did not return the DataStudio test executable")


def test_suite(binary, env, *names):
    names = ["desktop::live_catalog::nosql_security_fixture::" + name for name in names]
    args = [binary, "--exact", "--ignored", "--test-threads=1", "--format", "pretty", *names]
    result = subprocess.run(args, cwd=REPO, env=env, text=True, stdout=subprocess.PIPE)
    print(result.stdout, end="", flush=True)
    lines = result.stdout.splitlines()
    if result.returncode or any(f"test {name} ... ok" not in lines for name in names):
        raise RuntimeError("The requested NoSQL security tests did not all pass")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--with-fixtures", nargs=argparse.REMAINDER, metavar="COMMAND",
                        help="run a command with the private fixture directory in its environment")
    opts = parser.parse_args()
    if opts.with_fixtures == []:
        parser.error("--with-fixtures needs a command")
    cli = os.environ.get("CONTAINER_CLI", "docker")
    binary = build_tests() if opts.with_fixtures is None else None
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="datastudio-nosql-") as directory, ExitStack() as stack:
        root = Path(directory).resolve()
        provision_files(root)
        redis = start_databases(stack, cli, root)
        env = dict(os.environ, DATASTUDIO_NOSQL_SECURITY_FIXTURE=str(root))
        if opts.with_fixtures is not None:
            run(opts.with_fixtures, env=env)
        else:
            before = enumeration_counts(redis)
            test_suite(binary, env, "redis_restricts_production_to_authorized_exact_keys",
                       "mongo_limits_the_catalog_and_documents_to_the_reader_role")
            if enumeration_counts(redis) != before:
                raise RuntimeError("Redis received a key enumeration during production checks")
            test_suite(binary, env, "redis_local_prefix_search_uses_the_scan_account")
        check_no_redis_enumeration(redis)


if __name__ == "__main__":
    def interrupt(_signal, _frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupt)
    try:
        main()
    except subprocess.CalledProcessError as error:
        # Container output can include server data. The Rust tests use typed
        # errors and synthetic markers; surface their assertion failures.
        if error.cmd[0] == "cargo" and error.stdout:
            print(error.stdout, file=sys.stderr)
        sys.exit(f"Fixture command {error.cmd[0]} exited {error.returncode}.")
