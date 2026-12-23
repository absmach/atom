import { failure } from "@/lib/auth/session";

type PublicAuthConfig = {
  self_registration_enabled?: boolean;
  oauth_providers?: string[];
  email_verification_required: boolean;
  dev_allow_unverified_email_login: boolean;
};

export type Registration = {
  enabled: boolean;
  /** Where people may sign in with an account they have elsewhere. */
  providers: string[];
  /** A new account may sign in before its email address is verified. */
  signInAtOnce: boolean;
};

/** Whether people may create accounts here themselves. */
export async function fetchRegistration(
  signal?: AbortSignal,
): Promise<Registration> {
  const response = await fetch("/auth/public-config", { signal });
  if (!response.ok) throw await failure(response);
  const config = (await response.json()) as PublicAuthConfig;
  return {
    enabled: config.self_registration_enabled ?? false,
    providers: config.oauth_providers ?? [],
    signInAtOnce:
      !config.email_verification_required ||
      config.dev_allow_unverified_email_login,
  };
}

export const registrationQuery = {
  queryKey: ["registration"],
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchRegistration(signal),
  staleTime: Number.POSITIVE_INFINITY,
};
