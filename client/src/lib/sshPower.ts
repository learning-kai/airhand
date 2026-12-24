export type SshPowerAction = "restart" | "shutdown";

interface SshEndpoint { host: string; port: number; username: string }
interface SshProfileTarget extends SshEndpoint { id: string; authType: string; jump?: SshEndpoint | null }

/** A pin is scoped to the target server and the route used to reach it. */
export function sshPinKey(p: SshProfileTarget): string {
  const jump = p.jump ? [p.jump.host.toLowerCase(), p.jump.port || 22, p.jump.username] : null;
  return "yunshu.ssh.hostkey." + JSON.stringify([jump, p.host.toLowerCase(), p.port || 22]);
}

export function sameSshTarget(a: SshProfileTarget, b: SshProfileTarget): boolean {
  return a.id === b.id && a.username === b.username && a.authType === b.authType && sshPinKey(a) === sshPinKey(b);
}
