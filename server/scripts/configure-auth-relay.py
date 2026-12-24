#!/usr/bin/env python3
"""Add per-account relay permissions to the existing auth service and admin CLI."""
import argparse
import os
from datetime import datetime
from pathlib import Path
import shutil
import subprocess
import tempfile


ADMIN_ROUTE = r"""
  const relayMatch = p.match(/^\/v1\/admin\/users\/([^/]+)\/relay$/);
  if (relayMatch && req.method === 'POST') {
    const raw = await readBody(req);
    let body;
    try { body = JSON.parse(raw.toString('utf8') || '{}'); }
    catch { return json(res, 400, { error: 'invalid_json' }); }
    if (typeof body.allowed !== 'boolean') return json(res, 400, { error: 'invalid_relay_permission' });
    const user = loadUser(decodeURIComponent(relayMatch[1]));
    if (!user) return json(res, 404, { error: 'not_found' });
    user.relayAllowed = body.allowed;
    user.updatedAt = now();
    saveUser(user);
    return json(res, 200, { ok: true, user: publicUser(user) });
  }

"""

CLI_FUNCTIONS = r'''
# Per-account relay grants are stored by the authenticated account service.
print_relay_users() {
  api_call GET /v1/admin/users || return 1
  if [[ "$API_HTTP" != "200" ]]; then show_api_error; return 1; fi
  printf '%s' "$API_BODY" | python3 -c '
import json,sys
users=sorted(json.load(sys.stdin).get("users", []), key=lambda u: (str(u.get("phone", "")), str(u.get("id", ""))))
for i,user in enumerate(users, 1):
    status="允许中继兜底" if user.get("relay_allowed") is True else "仅 P2P"
    phone=str(user.get("phone", "")).replace("\n", " ").replace("\r", " ")
    print("  %d) %s  %s" % (i, phone, status))
'
}

set_user_relay() {
  local allowed="$1" label="仅 P2P" enc i
  [[ "$allowed" == "true" ]] && label="允许中继兜底"
  if ! fetch_users; then return 1; fi
  if [[ ${#USER_IDS[@]} -eq 0 ]]; then echo "当前没有账户用户。"; return 0; fi
  # Use the same cached list for display and selection.
  for i in "${!USER_IDS[@]}"; do
    printf '  %d) %s\n' $((i + 1)) "${USER_PHONES[$i]}"
  done
  if ! pick_user_index; then return 0; fi
  i=$((PICK_INDEX - 1))
  printf '将账户 %s 设置为 %s\n' "${USER_PHONES[$i]}" "$label"
  if ! confirm "确认更改该账户的中继权限？[y/N] "; then echo "已取消。"; return 0; fi
  enc=$(printf '%s' "${USER_IDS[$i]}" | python3 -c 'import sys,urllib.parse; print(urllib.parse.quote(sys.stdin.read(), safe=""))')
  api_call POST "/v1/admin/users/${enc}/relay" "{\"allowed\":${allowed}}" || return 1
  if [[ "$API_HTTP" != "200" ]]; then show_api_error; return 1; fi
  echo "中继权限已保存，后续连接请求按新权限校验。"
  print_relay_users
}

relay_menu() {
  local choice
  while true; do
    echo "----------------------------------------"
    echo "  AirHand 中继权限管理"
    echo "  1) 查看账户中继权限"
    echo "  2) 按序号允许中继兜底"
    echo "  3) 按序号恢复仅 P2P"
    echo "  4) 返回"
    if ! ask "请选择 [1-4]："; then return 0; fi
    choice="${REPLY// /}"
    case "$choice" in
      1) print_relay_users ;;
      2) set_user_relay true ;;
      3) set_user_relay false ;;
      4|"") return 0 ;;
      *) echo "请输入 1、2、3 或 4。" ;;
    esac
  done
}

'''


def replace_once(text, old, new):
    if text.count(old) != 1:
        raise ValueError("The installed source differs from the supported integration point")
    return text.replace(old, new, 1)


def patch_auth(text):
    if "const relayMatch =" in text:
        if text.count("relay_allowed: user.relayAllowed === true,") != 1:
            raise ValueError("Incomplete relay permission integration")
        return text
    text = replace_once(text, "    id: u.id,\n    phone: u.phone,", "    id: u.id,\n    phone: u.phone,\n    relay_allowed: u.relayAllowed === true,")
    text = replace_once(text, "    id: user.id,\n    phone: user.phone,\n    dav_username:", "    id: user.id,\n    phone: user.phone,\n    relay_allowed: user.relayAllowed === true,\n    dav_username:")
    return replace_once(text, "  const disableMatch =", ADMIN_ROUTE + "  const disableMatch =")


def patch_cli(text):
    if "relay_menu() {" in text:
        return text
    text = replace_once(text, "main_menu() {", CLI_FUNCTIONS + "main_menu() {")
    start = text.index("main_menu() {")
    end = text.index("\nusage() {", start)
    menu = text[start:end]
    menu = replace_once(menu, '    echo "  5) 账户用户管理"', '    echo "  5) 账户用户管理"\n    echo "  6) 中继权限管理"')
    menu = replace_once(menu, '请选择 [1-5]', '请选择 [1-6]')
    menu = replace_once(menu, '      5) users_menu ;;', '      5) users_menu ;;\n      6) relay_menu ;;')
    menu = menu.replace('请输入 1、2、3、4 或 5。', '请输入 1、2、3、4、5 或 6。')
    text = text[:start] + menu + text[end:]
    return replace_once(text, '  5  账户用户管理（查看 / 禁用 / 启用 / 删除；不能通过接口新建）', '  5  账户用户管理（查看 / 禁用 / 启用 / 删除；不能通过接口新建）\n  6  中继权限管理（查看 / 允许中继兜底 / 恢复仅 P2P）')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--auth-root", type=Path, required=True)
    parser.add_argument("--admin-cli", type=Path, required=True)
    parser.add_argument("--backup-dir", type=Path)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    auth = args.auth_root.resolve() / "server.mjs"
    cli = args.admin_cli.resolve()
    updates = [(auth, patch_auth(auth.read_text(encoding="utf-8"))), (cli, patch_cli(cli.read_text(encoding="utf-8")))]
    with tempfile.TemporaryDirectory(prefix="yunshu-relay-check-") as directory:
        for index, (target, content) in enumerate(updates):
            candidate = Path(directory) / ("server.mjs" if index == 0 else "yunshu-allowlist")
            candidate.write_text(content, encoding="utf-8")
            subprocess.run(["node", "--check", str(candidate)] if index == 0 else ["bash", "-n", str(candidate)], check=True)
        if not args.apply:
            print("Auth service and admin menu integration passed syntax validation")
            return
        if args.backup_dir is None:
            raise ValueError("--backup-dir is required when applying the integration")
        backup = args.backup_dir.resolve() / datetime.utcnow().strftime("%Y%m%dT%H%M%S%fZ")
        backup.mkdir(parents=True, mode=0o700)
        for target, _ in updates:
            shutil.copy2(str(target), str(backup / target.name))
        try:
            for target, content in updates:
                temporary = target.with_name(target.name + ".relay-update")
                shutil.copy2(str(target), str(temporary))
                temporary.write_text(content, encoding="utf-8")
                stat = target.stat()
                os.chown(str(temporary), stat.st_uid, stat.st_gid)
                temporary.replace(target)
        except BaseException:
            for target, _ in updates:
                shutil.copy2(str(backup / target.name), str(target))
            raise
        print("Auth service and admin menu updated with a rollback copy")


if __name__ == "__main__":
    main()
