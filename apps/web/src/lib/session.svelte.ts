// Who is logged in, shared by every page.

import { ApiError, get, post, setToken, whenLoggedOut, getToken } from "./api";
import { deviceName } from "./format";
import { Permission, Role, type LoginResponse, type Me } from "./types";

export const session = $state<{ me: Me | null; checked: boolean }>({ me: null, checked: false });

whenLoggedOut(() => {
  setToken(null);
  session.me = null;
});

/**
 * Restores saved session.
 * saved token -> session.me = { display_name: "Ana", .. }
 */
export async function restore(): Promise<void> {
  if (!getToken()) {
    session.checked = true;
    return;
  }
  try {
    session.me = await get<Me>("Me", "/v1/auth/me");
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) setToken(null);
  } finally {
    session.checked = true;
  }
}

/**
 * Refreshes current user.
 * new permission granted -> menu shows it
 */
export async function refreshMe(): Promise<void> {
  if (!session.me) return;
  try {
    session.me = await get<Me>("Me", "/v1/auth/me");
  } catch {
    // Offline: keep what we have. A 401 already logged out via whenLoggedOut.
  }
}

/**
 * Logs the user in.
 * ("ana", "secret") -> session.me = { display_name: "Ana", .. }
 */
export async function login(username: string, password: string): Promise<void> {
  const resp = await post<LoginResponse>(
    "/v1/auth/login",
    "LoginRequest",
    { username, password, device_label: deviceName(navigator.userAgent) },
    "LoginResponse",
  );
  setToken(resp.token);
  session.me = resp.me;
}

/**
 * Logs the user out.
 * session.me = Ana -> session.me = null
 */
export async function logout(): Promise<void> {
  try {
    await post("/v1/auth/logout", null, null, null);
  } finally {
    setToken(null);
    session.me = null;
  }
}

/**
 * Checks admin role.
 * role Admin -> true
 */
export function isAdmin(): boolean {
  return session.me?.role === Role.Admin;
}

/**
 * Checks a permission.
 * (staff with Scan, Permission.Scan) -> true
 */
export function can(permission: Permission): boolean {
  const me = session.me;
  return !!me && (me.role === Role.Admin || me.permissions.includes(permission));
}
