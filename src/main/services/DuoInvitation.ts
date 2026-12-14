import { DUO_INVITATION_TTL_MS, parseDuoInvite } from "./CanvasDuoService.ts";

let pending: { raw: string; expiresAt: number } | undefined;

export function acceptDuoInvitation(raw: unknown): boolean {
  if (typeof raw !== "string") return false;
  try {
    parseDuoInvite(raw);
  } catch {
    return false;
  }
  pending = { raw, expiresAt: Date.now() + DUO_INVITATION_TTL_MS };
  return true;
}

export function takeDuoInvitation(): string | undefined {
  const invitation = pending;
  pending = undefined;
  if (invitation && invitation.expiresAt > Date.now()) return invitation.raw;
  return undefined;
}
