#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""换成新版的自带总览，或核对现有的一份（docs/design-overview-pack.md 第 3 节）。只用标准库。

总览在独立仓库 deletexiumu/eve-overview 里维护，成品在它的 dist/ 下：常规版与闪烁版，只有闪烁不同。
这里存字节相同的副本和 manifest.json。每份的 released 是发布过的每一版的 SHA-256：
应用靠它认出「总览文件夹里的旧文件是我们放的」，所以只能在末尾加，不能删。

用法：
  python3 shared/tools/update_overview.py <dist 目录> <版本>   换成新版，版本如 2026.12.27
  python3 shared/tools/update_overview.py --check              核对散列、标签名与文件名，CI 里运行
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
from pathlib import Path

FOLDER = Path(__file__).resolve().parents[1] / "static/overview"
MANIFEST = FOLDER / "manifest.json"


def tab_names(text: str) -> list[str]:
    """从成品里按顺序取出标签名。成品由 PyYAML 生成，写法固定，不必为此引入解析 YAML 的库。"""
    _, _, tabs = text.partition("\ntabSetup:\n")
    return re.findall(r"- - name\n      - (.+)", tabs)


def digest(data: bytes) -> str:
    """SHA-256 的十六进制写法。"""
    return hashlib.sha256(data).hexdigest()


def problems(manifest: dict) -> list[str]:
    """列出成品与 manifest 对不上的地方。"""
    found = []
    for pack in manifest["packs"]:
        name, released = pack["name"], pack["released"]
        data = (FOLDER / pack["file"]).read_bytes()
        if released[-1:] != [digest(data)]:
            found.append(f"{name}：released 的最后一项不是 {pack['file']} 的 SHA-256（换行被改过，或没用本脚本更新）")
        if len(set(released)) != len(released):
            found.append(f"{name}：released 里有重复的散列")
        if tab_names(data.decode()) != manifest["tabs"]:
            found.append(f"{name}：tabs 与成品里的标签名不一致")
        # 名字就是写进总览文件夹的文件名，要在两个平台上都合法，也不能带路径。
        if re.search(r'[\\/:*?"<>|]', name) or name.startswith("."):
            found.append(f"{name}：不能用作文件名")
    # 目录里不留用不到的成品，否则会一起打进应用包。
    if {path.name for path in FOLDER.glob("*.yaml")} != {pack["file"] for pack in manifest["packs"]}:
        found.append("目录里的 .yaml 与 packs 不一致")
    return found


def update(manifest: dict, dist: Path, version: str) -> None:
    """从 dist 目录复制每一份，散列加到 released 末尾，再写回 manifest。"""
    for pack in manifest["packs"]:
        data = (dist / f"{pack['name']}.yaml").read_bytes()
        # 换回以前的一版时也移到末尾：末尾的那一版才是当前版。
        released = [item for item in pack["released"] if item != digest(data)]
        pack["released"] = [*released, digest(data)]
        manifest["tabs"] = tab_names(data.decode())
        (FOLDER / pack["file"]).write_bytes(data)
    manifest["version"] = version
    MANIFEST.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def main() -> int:
    """按参数更新或核对；有问题时逐条打印并返回 1。"""
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    if sys.argv[1:] != ["--check"]:
        if len(sys.argv) != 3:
            print(__doc__)
            return 2
        update(manifest, Path(sys.argv[1]), sys.argv[2])
    found = problems(manifest)
    for line in found:
        print(line, file=sys.stderr)
    if not found:
        print(f"自带总览 {manifest['version']}：{len(manifest['packs'])} 份，核对通过")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
