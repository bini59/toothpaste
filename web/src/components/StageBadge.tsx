import type { Stage } from "../types";
import { Badge } from "../ui";
import { STAGES } from "../lib";

export function StageBadge({ stage }: { stage: Stage }) {
  const [label, status] = STAGES[stage];
  return <Badge status={status} className="whitespace-nowrap">{label}</Badge>;
}
