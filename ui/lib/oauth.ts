/** What an app asks for, in words for whom it asks. */
const WORDS: Record<string, string> = {
  read: "See everything you may see",
  write:
    "See everything you may see, and change it where you may, but not people or tenants",
  openid: "Know which account is yours",
  profile: "See your name and picture",
  email: "See your email address",
  offline_access: "Stay connected while you are away",
};

/** `scope` in words; one on a model, `Order:read`, says itself. */
export function scopeText(scope: string) {
  const [model, action] = scope.split(":");
  return WORDS[scope] ?? (action ? `${model}: ${action}` : scope);
}
