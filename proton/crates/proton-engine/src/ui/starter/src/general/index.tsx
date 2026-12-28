// The general screen: any list, page or form as the plan has it. A screen of
// this app's own (own.ts) takes its place, and may use these parts.
import { useAddress } from "../address"
import type { Screen } from "../plan"
import { RecordForm } from "./form"
import { List } from "./list"
import { Detail } from "./detail"
import { go } from "../address"
import { Page } from "../kit"
import { plan } from "../plan"

export function General({ screen, id }: { screen: Screen; id: string }) {
  const { query } = useAddress()
  if (screen.kind === "list") return <List screen={screen} />
  if (screen.kind === "detail") return <Detail screen={screen} id={id} />
  const to = (record: string) => {
    const of = (kind: string) => plan.screens.find((s) => s.kind === kind && s.model === screen.model)
    const page = of("detail")
    go(page ? `/${page.id}/${record}` : `/${of("list")?.id ?? ""}`)
  }
  return (
    <Page screen={screen.id} title={screen.title}>
      <div className="max-w-xl">
        <RecordForm form={screen} id={id || undefined} given={Object.fromEntries(query)} done={to} />
      </div>
    </Page>
  )
}
