import type { ComponentType } from "react"

/**
 * The screens made for this app, by their id in screens.toml. Each takes the
 * place of the general one, which shows every screen that is not here.
 */
export const own: Record<string, ComponentType<{ id: string }>> = {}
