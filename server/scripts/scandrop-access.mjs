import { createHmac, timingSafeEqual } from 'node:crypto';

const accountRoom = /^[a-f0-9]{32}$/;
const signals = new Set(['crypto-hello', 'rtc-offer', 'rtc-answer', 'rtc-ice', 'rtc-bye', 'rtc-reprobe',
  'file-offer', 'file-accept', 'file-decline', 'file-ack', 'file-end', 'ping']);

function verifyTicket(ticket, room, key) {
  if (typeof ticket !== 'string' || ticket.length > 180 || key?.length !== 32) return null;
  const fields = ticket.split('.');
  if (fields.length !== 5) return null;
  const [version, id, expires, grant, signature] = fields;
  const now = Math.floor(Date.now() / 1000);
  if (version !== 'v1' || id !== room || !/^\d{10}$/.test(expires) || Number(expires) < now ||
      Number(expires) > now + 120 || !/^[01]$/.test(grant) || !/^[a-f0-9]{64}$/.test(signature)) return null;
  const mac = createHmac('sha256', key).update(fields.slice(0, 4).join('.')).digest();
  return timingSafeEqual(mac, Buffer.from(signature, 'hex')) ? grant === '1' : null;
}

export function admitRoom(ws, room, signingKey, enter) {
  if (!accountRoom.test(room)) { ws.relayAllowed = false; enter(); return; }
  const deadline = setTimeout(() => ws.close(1008, 'Account room authentication required'), 5000);
  ws.once('close', () => clearTimeout(deadline));
  ws.once('message', (data, binary) => {
    clearTimeout(deadline);
    let grant = null;
    if (!binary && data.length <= 512) {
      try {
        const message = JSON.parse(data.toString());
        if (message.type === 'room-auth') grant = verifyTicket(message.ticket, room, signingKey);
      } catch {}
    }
    if (grant === null) { ws.close(1008, 'Account room authentication failed'); return; }
    ws.relayAllowed = grant;
    enter();
  });
}

export function canForward(ws, data, binary) {
  if (ws.relayAllowed === true) return true;
  if (binary || data.length > 32768) return false;
  const text = data.toString();
  if (text === 'ping') return true;
  try { return signals.has(JSON.parse(text)?.type); }
  catch { return false; }
}
