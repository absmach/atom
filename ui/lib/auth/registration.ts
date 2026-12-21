import { failure } from "@/lib/auth/session";

type PublicAuthConfig = {
  self_registration_enabled?: boolean;
  email_verification_required: boolean;
  dev_allow_unverified_email_login: boolean;
};

export type Registration = {
  enabled: boolean;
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
