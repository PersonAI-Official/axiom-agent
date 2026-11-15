"""Prepare the pinned, offline JDBC runtime for one Tauri target.

Drivers come from Maven Central and are verified against publisher checksum
sidecars plus the pinned DRIVER_SHA256 hashes. The pinned set is OceanBase
Connector/J, DmJdbcDriver8, kingbase8 (KingbaseES) and ojdbc11. The JRE comes from a mirror
list (Tsinghua TUNA first so domestic networks work without GitHub access,
Adoptium GitHub releases as fallback) or the optional AXIOM_JRE_ARCHIVE file,
and is verified against the pinned JRE_SHA256 hashes, which are the integrity
gate regardless of source. The output is resources/runtime/{jre,jdbc}; Tauri
bundles that directory as application data. Compiling the bridge class needs a
local JDK (javac >= 21), found via JAVA_HOME, PATH, or common install
directories; the bundled runtime itself is only a JRE.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import io
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from typing import Optional

ROOT = Path(__file__).resolve().parents[1]
RUNTIME = ROOT / "resources" / "runtime"
JRE_VERSION = "21.0.12.1_1"
JRE_TAG = "jdk-21.0.12.1%2B1"
DRIVERS = {
    "oceanbase-client-2.4.18": "com/oceanbase/oceanbase-client/2.4.18",
    "DmJdbcDriver8-8.1.5.45": "com/dameng/DmJdbcDriver8/8.1.5.45",
    "kingbase8-9.0.1": "cn/com/kingbase/kingbase8/9.0.1",
    "ojdbc11-23.26.3.0.0": "com/oracle/database/jdbc/ojdbc11/23.26.3.0.0",
}
# Maven Central 对国内网络常有间歇性 TLS 重置；阿里云镜像同源同校验文件，
# 固定的 DRIVER_SHA256 是最终完整性门禁，镜像顺序不影响安全性。
MAVEN_MIRRORS = [
    "https://maven.aliyun.com/repository/central",
    "https://repo.maven.apache.org/maven2",
]
JRE_SHA256 = {
    "windows-x64": "d35f31e712f0fcf6ac5a093edc90204fbff22f720ba3950bd09d331d5e621636",
    "windows-aarch64": "e82cc17e0bf89a25b0b0ed106d072f2ea420587d0a6870534b71b1dce3ae28c3",
    "linux-x64": "2413149700df0f7d440500a84a8f764c535f21e5a5e87d38328b64eec2c5b500",
    "linux-aarch64": "14be1f35ebdbd1f6e8d57eb911a3ffb74d6d9aa255abc5daf2b1302002cf2cf2",
    "mac-x64": "6717ec641fd9ce0bb209ca083ee23b42202ac68cb6fcc5753496e0e4a0f41989",
    "mac-aarch64": "dec50fc6f9fcd4fe3ae8cabf5a5fa68f6afc48841f7698e468e9aa5d54beed84",
}
DRIVER_SHA256 = {
    "oceanbase-client-2.4.18": "783b1f07de6205548d8caae62dea4d51156fffe6056f8bae172b3475cccf6864",
    "DmJdbcDriver8-8.1.5.45": "551cbdb59142af00841828a8737cbeae29bcb306db8e026686b580ae01b240db",
    "kingbase8-9.0.1": "662ad6f0646cc3fb9b552c9fff93e09bf9eb12e4a9f33f0dec18a624cb48104c",
    "ojdbc11-23.26.3.0.0": "764cc3f88454d1be117e155d01ed617467b984c9c68f13090dd6083799d2bb8c",
}
# kingbase8 JAR 只在 POM / MANIFEST 里声明 Apache-2.0，不含协议全文，
# 需单独取其 SPDX 全文（三个 jsdelivr/raw 源内容一致，固定 SHA-256 为门禁）。
APACHE_LICENSE_SHA256 = "074e6e32c86a4c0ef8b3ed25b721ca23aca83df277cd88106ef7177c354615ff"
ARCHES = {"x86_64": "x64", "amd64": "x64", "aarch64": "aarch64", "arm64": "aarch64"}
SYSTEMS = {"Windows": "windows", "Linux": "linux", "Darwin": "mac"}
JAVAC_RELEASE = 21


def download(url: str, attempts: int = 3) -> bytes:
    # 单源瞬时 TLS 重置/抖动重试：间歇性网络干扰下避免整次打包作废
    last_error: OSError | None = None
    for _ in range(attempts):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "axiom-agent-build"}), timeout=120) as response:
                return response.read()
        except OSError as error:
            last_error = error
    assert last_error is not None
    raise last_error


def download_first(urls: list[str]) -> bytes:
    """Fetch from the first reachable source; callers enforce the pinned checksums."""
    failures = []
    for url in urls:
        try:
            return download(url)
        except OSError as error:
            failures.append(f"{url}: {error}")
    raise RuntimeError("All download sources failed:\n" + "\n".join(failures))


def verified(urls: list[str], algorithm: str) -> bytes:
    """校验并返回构件：校验 sidecar 与构件均从首个可达镜像取（镜像间内容一致），
    调用方持有的固定 SHA256 是跨镜像的最终完整性门禁。"""
    suffix = ".sha256.txt" if algorithm == "sha256" else ".sha1"
    expected = download_first([url + suffix for url in urls]).decode().split()[0].lower()
    if len(expected) != hashlib.new(algorithm).digest_size * 2:
        raise RuntimeError(f"Invalid {algorithm} checksum published for {urls[0]}")
    data = download_first(urls)
    actual = hashlib.new(algorithm, data).hexdigest()
    if actual != expected:
        raise RuntimeError(f"Checksum mismatch for {urls[0]}: {actual} != {expected}")
    return data


def unpack_jre(data: bytes, archive_name: str, target: Path) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        extracted = Path(tmp)
        if archive_name.endswith(".zip"):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                for member in archive.infolist():
                    path = (extracted / member.filename).resolve()
                    if not path.is_relative_to(extracted.resolve()):
                        raise RuntimeError("Unsafe JRE ZIP path")
                archive.extractall(extracted)
        else:
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
                try:
                    # Temurin archives contain legitimate symlinks. The data
                    # filter accepts links that stay inside the extraction root
                    # while rejecting traversal paths and special files.
                    archive.extractall(extracted, filter="data")
                except tarfile.FilterError as error:
                    raise RuntimeError(f"Unsafe JRE TAR entry: {error}") from error
        homes = [p.parent.parent for p in extracted.rglob("bin/java*") if p.name in {"java", "java.exe"}]
        if len(homes) != 1:
            raise RuntimeError(f"Expected one JRE home, found {len(homes)}")
        if target.exists():
            shutil.rmtree(target)
        shutil.copytree(homes[0], target)
        if not (target / "legal").is_dir() and not (target / "LICENSE").is_file():
            raise RuntimeError("Temurin license files missing from JRE")


def javac_version(javac: Path) -> Optional[tuple[int, ...]]:
    """Return the javac version tuple, or None when the binary cannot run or be parsed."""
    try:
        result = subprocess.run([str(javac), "-version"], capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return None
    match = re.search(r"javac (\d+(?:\.\d+)*)", result.stdout + result.stderr)
    return tuple(int(part) for part in match.group(1).split(".")) if match else None


def find_javac() -> Path:
    """Locate a JDK javac able to target release 21; the bundled runtime is a JRE and ships no compiler."""
    system = platform.system()
    name = "javac.exe" if system == "Windows" else "javac"
    java_home = os.environ.get("JAVA_HOME")
    homes = [Path(java_home)] if java_home else []
    on_path = shutil.which(name)
    if on_path:
        homes.append(Path(on_path).parents[1])
    roots = [Path.home() / ".jdks"]
    if system == "Windows":
        roots += [Path("C:/Program Files/Java"), Path("C:/Program Files/Eclipse Adoptium")]
    elif system == "Linux":
        roots.append(Path("/usr/lib/jvm"))
    elif system == "Darwin":
        roots.append(Path("/Library/Java/JavaVirtualMachines"))
    homes += [home for root in roots for home in root.glob("*") if home.is_dir()]
    home_root = Path(java_home).resolve() if java_home else None
    best: Optional[tuple[tuple[int, ...], Path]] = None
    seen = set()
    for home in homes:
        javac = home / "bin" / name
        if not javac.is_file() and system == "Darwin":
            javac = home / "Contents" / "Home" / "bin" / name
        if not javac.is_file():
            continue
        resolved = javac.resolve()
        if resolved in seen:
            continue
        seen.add(resolved)
        version = javac_version(javac)
        if not version or version < (JAVAC_RELEASE,):
            continue
        if home_root and resolved.is_relative_to(home_root):
            return javac
        if best is None or version > best[0]:
            best = (version, javac)
    if best:
        return best[1]
    raise RuntimeError(
        f"No JDK with javac >= {JAVAC_RELEASE} found for compiling jdbc-bridge; the downloaded "
        "runtime is a JRE and cannot compile it. Install a JDK 21+ or set JAVA_HOME to one."
    )


def prepare(target: str) -> None:
    system, arch = target.split("-", 1)
    if system not in {"windows", "linux", "mac"} or arch not in {"x64", "aarch64"}:
        raise RuntimeError(f"Unsupported target: {target}")
    archive_name = f"OpenJDK21U-jre_{arch}_{system}_hotspot_{JRE_VERSION}." + ("zip" if system == "windows" else "tar.gz")
    sources = [
        f"https://mirrors.tuna.tsinghua.edu.cn/Adoptium/21/jre/{arch}/{system}/{archive_name}",
        f"https://github.com/adoptium/temurin21-binaries/releases/download/{JRE_TAG}/{archive_name}",
    ]
    local_archive = os.environ.get("AXIOM_JRE_ARCHIVE")
    if local_archive:
        print(f"Using and verifying {local_archive}", flush=True)
        jre_data = Path(local_archive).read_bytes()
    else:
        print(f"Downloading and verifying {archive_name}", flush=True)
        jre_data = download_first(sources)
    if hashlib.sha256(jre_data).hexdigest() != JRE_SHA256[target]:
        raise RuntimeError("Pinned Temurin JRE checksum mismatch")
    unpack_jre(jre_data, archive_name, RUNTIME / "jre")

    jdbc = RUNTIME / "jdbc"
    jdbc.mkdir(parents=True, exist_ok=True)
    notices = []
    for name, path in DRIVERS.items():
        for ext in ("jar", "pom"):
            sources = [f"{mirror}/{path}/{name}.{ext}" for mirror in MAVEN_MIRRORS]
            print(f"Downloading and verifying {name}.{ext}", flush=True)
            content = verified(sources, "sha1")
            if ext == "jar" and hashlib.sha256(content).hexdigest() != DRIVER_SHA256[name]:
                raise RuntimeError(f"Pinned JDBC driver checksum mismatch: {name}")
            (jdbc / f"{name}.{ext}").write_bytes(content)
        pom = ET.parse(jdbc / f"{name}.pom")
        ns = {"m": "http://maven.apache.org/POM/4.0.0"}
        licenses = [(node.findtext("m:name", default="", namespaces=ns), node.findtext("m:url", default="", namespaces=ns)) for node in pom.findall(".//m:licenses/m:license", ns)]
        if not licenses:
            raise RuntimeError(f"{name} POM declares no license")
        notices.append(f"{name}: " + "; ".join(f"{label} ({license_url})" for label, license_url in licenses))
        with zipfile.ZipFile(jdbc / f"{name}.jar") as jar:
            license_files = [n for n in jar.namelist() if n.upper().startswith("META-INF/") and any(word in n.upper() for word in ("LICENSE", "NOTICE", "COPYRIGHT")) and not n.endswith("/")]
            for entry in license_files:
                (jdbc / f"{name}-{Path(entry).name}").write_bytes(jar.read(entry))
        if name.startswith("oceanbase-client") and not license_files:
            # The 2.4.18 JAR omits the LGPL text; bundle the driver's upstream LICENSE.
            license_text = download_first([
                "https://raw.githubusercontent.com/oceanbase/obconnector-j/master/LICENSE",
                "https://cdn.jsdelivr.net/gh/oceanbase/obconnector-j@master/LICENSE",
                "https://fastly.jsdelivr.net/gh/oceanbase/obconnector-j@master/LICENSE",
                "https://gcore.jsdelivr.net/gh/oceanbase/obconnector-j@master/LICENSE",
            ])
            if hashlib.sha256(license_text).hexdigest() != "c8cfa082f122323774057c2808eb7e796703bde9459fa04ff6f2c9cc25f74eff":
                raise RuntimeError("OceanBase LGPL license checksum mismatch")
            (jdbc / f"{name}-LICENSE.txt").write_bytes(license_text)
        if name.startswith("kingbase8") and not license_files:
            # The kingbase8 JAR declares Apache-2.0 (POM + MANIFEST Bundle-License) but
            # ships no license text; bundle the Apache-2.0 text from SPDX mirrors.
            license_text = download_first([
                "https://cdn.jsdelivr.net/gh/spdx/license-list-data@main/text/Apache-2.0.txt",
                "https://gcore.jsdelivr.net/gh/spdx/license-list-data@main/text/Apache-2.0.txt",
                "https://raw.githubusercontent.com/spdx/license-list-data/main/text/Apache-2.0.txt",
            ])
            if hashlib.sha256(license_text).hexdigest() != APACHE_LICENSE_SHA256:
                raise RuntimeError("Apache-2.0 license checksum mismatch")
            (jdbc / f"{name}-LICENSE.txt").write_bytes(license_text)
    (jdbc / "THIRD-PARTY-NOTICES.txt").write_text("JDBC runtime bundled for offline operation.\n" + "\n".join(notices) + "\nTemurin JRE 21: Eclipse Public License 2.0 and GPLv2 with Classpath Exception; see jre/legal.\n", encoding="utf-8")

    with tempfile.TemporaryDirectory() as build:
        javac = find_javac()
        print(f"Compiling JdbcBridge with {javac}", flush=True)
        subprocess.run([str(javac), "--release", str(JAVAC_RELEASE), "-d", build, str(ROOT / "jdbc-bridge" / "JdbcBridge.java")], check=True)
        with zipfile.ZipFile(jdbc / "jdbc-bridge.jar", "w", compression=zipfile.ZIP_DEFLATED) as jar:
            jar.write(Path(build) / "JdbcBridge.class", "JdbcBridge.class")
    native = SYSTEMS.get(platform.system()) == system and ARCHES.get(platform.machine().lower()) == arch
    verify(launch=native, system=system)


def verify(launch: bool = True, system: Optional[str] = None) -> None:
    system = system or SYSTEMS.get(platform.system())
    java = RUNTIME / "jre" / "bin" / ("java.exe" if system == "windows" else "java")
    jdbc = RUNTIME / "jdbc"
    required = [java, jdbc / "jdbc-bridge.jar", jdbc / "THIRD-PARTY-NOTICES.txt", *(jdbc / f"{name}.jar" for name in DRIVERS), *(jdbc / f"{name}.pom" for name in DRIVERS)]
    for name in DRIVERS:
        if not list(jdbc.glob(f"{name}-*LICENSE*")) and not list(jdbc.glob(f"{name}-*license*")):
            raise RuntimeError(f"License text missing for {name}")
    missing = [str(file) for file in required if not file.is_file()]
    if missing:
        raise RuntimeError("Missing offline JDBC runtime files: " + ", ".join(missing))
    for name, expected in DRIVER_SHA256.items():
        if hashlib.sha256((jdbc / f"{name}.jar").read_bytes()).hexdigest() != expected:
            raise RuntimeError(f"Bundled JDBC driver checksum mismatch: {name}")
    if not launch:
        print("Cross-architecture runtime files checked; launch check requires the target architecture")
        return
    result = subprocess.run([str(java), "-version"], capture_output=True, text=True, timeout=20)
    if result.returncode or "21." not in result.stderr:
        raise RuntimeError("Bundled Temurin JRE 21 failed its offline launch check")
    result = subprocess.run([str(java), "-cp", str(jdbc / "jdbc-bridge.jar"), "JdbcBridge"], input="", capture_output=True, text=True, timeout=20)
    if result.returncode:
        raise RuntimeError("Bundled JDBC bridge failed its offline launch check: " + result.stderr)
    for name, driver_type in (("oceanbase-client-2.4.18", "oceanbase"), ("DmJdbcDriver8-8.1.5.45", "dameng8"), ("kingbase8-9.0.1", "kingbase"), ("ojdbc11-23.26.3.0.0", "oracle")):
        classpath = str(jdbc / "jdbc-bridge.jar") + (";" if system == "windows" else ":") + str(jdbc / f"{name}.jar")
        result = subprocess.run([str(java), "-cp", classpath, "JdbcBridge"], input=f"LOAD\t{driver_type}\n", capture_output=True, text=True, timeout=20)
        if result.returncode or not result.stdout.startswith("OK\tLOAD"):
            raise RuntimeError(f"Bundled {driver_type} JDBC driver failed offline loading: {result.stdout} {result.stderr}")
        # Loading a driver alone misses failures in its connection path. Use a
        # refused loopback port and require a protocol error instead of a crash.
        encode = lambda value: base64.b64encode(value.encode()).decode()
        request = "\t".join(["CONNECT", driver_type, encode("127.0.0.1"), "1", encode("test"), encode("test"), encode("test"), encode("{}"), encode("disabled"), encode("service")]) + "\n"
        result = subprocess.run([str(java), "-cp", classpath, "JdbcBridge"], input=request, capture_output=True, text=True, timeout=35)
        if result.returncode or not result.stdout.startswith("ERR\t"):
            raise RuntimeError(f"Bundled {driver_type} connection failure escaped the bridge protocol: {result.stdout} {result.stderr}")
    print("Offline JDBC runtime verification passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--target", default=f"{SYSTEMS.get(platform.system())}-{ARCHES.get(platform.machine().lower())}")
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if args.verify:
        target_system, target_arch = args.target.split("-", 1)
        native = SYSTEMS.get(platform.system()) == target_system and ARCHES.get(platform.machine().lower()) == target_arch
        verify(launch=native, system=target_system)
    else:
        prepare(args.target)
