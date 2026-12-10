// Plan history on `/plan` (`plan_list_versions`, newest first).
import {
  Badge,
  Card,
  DataTable,
  ErrorState,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { toAppError, type PlanVersionSummary } from "../../lib/types";
import { fmtDateTime } from "../research/researchFormat";
import { PLAN_COPY, STATUS_LABEL } from "./planCopy";
import { usePlanVersions } from "./queries";

const STATUS_TONE = { draft: "outline", accepted: "info", superseded: "neutral" } as const;

const COLUMNS: readonly DataTableColumn<PlanVersionSummary>[] = [
  { key: "version", header: PLAN_COPY.colVersion, cell: (v) => PLAN_COPY.version(v.version) },
  { key: "title", header: PLAN_COPY.colTitle, cell: (v) => v.title },
  {
    key: "status",
    header: PLAN_COPY.colStatus,
    cell: (v) => <Badge tone={STATUS_TONE[v.status]}>{STATUS_LABEL[v.status]}</Badge>,
  },
  {
    key: "saved",
    header: PLAN_COPY.colSaved,
    numeric: true,
    cell: (v) => fmtDateTime(v.createdAt),
  },
  {
    key: "accepted",
    header: PLAN_COPY.colAccepted,
    numeric: true,
    cell: (v) => (v.acceptedAt ? fmtDateTime(v.acceptedAt) : "—"),
  },
];

export function PlanVersions() {
  const versions = usePlanVersions();
  return (
    <Card title={PLAN_COPY.versionsTitle} flush>
      {versions.isPending ? (
        <div className="p-4">
          <Skeleton w="100%" h={80} />
        </div>
      ) : versions.isError ? (
        <div className="p-4">
          <ErrorState error={toAppError(versions.error)} onRetry={() => void versions.refetch()} />
        </div>
      ) : versions.data.length === 0 ? (
        <p className="p-4 text-[13px] text-muted">{PLAN_COPY.versionsEmpty}</p>
      ) : (
        <DataTable
          caption={PLAN_COPY.versionsTitle}
          columns={COLUMNS}
          rows={versions.data}
          rowKey={(v) => String(v.version)}
        />
      )}
    </Card>
  );
}
