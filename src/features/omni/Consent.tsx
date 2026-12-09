// Omni entitlement and consent (docs/UI_SPEC.md §5.8 "Not entitled", §5.10 Settings › Omni;
// IPC.md `omni_entitlement_status`, `omni_agreements`, `omni_enable`, `omni_opt_out`).
//
// Omni only gets account data after the user reads the agreements and presses "Enable".

import { Button, Callout, ErrorState, Skeleton } from "../../components";
import { toAppError, type ShownAgreement } from "../../lib/types";
import { useOmniStore } from "./omniStore";
import { useEnableOmni, useOmniAgreements, useOmniEntitlement, useOptOutOmni } from "./queries";

export const NOT_ENTITLED_TEXT = "Omni needs access to your account data.";
export const REVIEW_AND_ENABLE = "Review and enable…";

/** Dock body when Omni isn't enabled for the account. */
export function NotEntitled() {
  const showConsent = useOmniStore((s) => s.showConsent);
  return (
    <div className="flex flex-col items-start gap-3 p-4" data-testid="omni-not-entitled">
      <p className="text-[14px] text-text">{NOT_ENTITLED_TEXT}</p>
      <Button variant="primary" onClick={showConsent}>
        {REVIEW_AND_ENABLE}
      </Button>
    </div>
  );
}

/** The consent screen: the agreements (each readable in full), "Enable", "Not now". */
export function ConsentScreen() {
  const showChat = useOmniStore((s) => s.showChat);
  const agreements = useOmniAgreements();
  const enable = useEnableOmni();

  // Exactly what is on screen: Rust refuses if any of these changed since.
  const shown: ShownAgreement[] = (agreements.data ?? []).map((a) => ({
    agreementKey: a.agreement_key,
    agreementId: a.agreement_id,
    documentSha256: a.document_sha256,
  }));
  // While the agreements are being fetched again (after "The agreement changed"), the
  // screen may still show the old text: don't accept it.
  const canEnable = shown.length > 0 && !enable.isPending && !agreements.isFetching;

  function onEnable() {
    if (!canEnable) return;
    enable.mutate(shown, { onSuccess: () => showChat() });
  }

  return (
    <section aria-labelledby="omni-consent-title" className="flex flex-col gap-4 p-4">
      <h2 id="omni-consent-title" className="text-[15px] font-semibold text-text">
        Let Omni read your account data
      </h2>
      <p className="text-[13px] text-text-2">
        Omni uses your balances, positions and orders to answer questions. Read the agreements below
        before you enable it. You can turn this off in Settings at any time.
      </p>

      {agreements.isPending ? (
        <div className="flex flex-col gap-2">
          <Skeleton w="100%" h={20} />
          <Skeleton w="70%" h={20} />
        </div>
      ) : agreements.isError ? (
        <ErrorState
          error={toAppError(agreements.error)}
          onRetry={() => void agreements.refetch()}
        />
      ) : agreements.data.length === 0 ? (
        <p className="text-[13px] text-muted">No agreements are available right now.</p>
      ) : (
        <ul aria-label="Agreements" className="flex flex-col gap-2">
          {agreements.data.map((a) => (
            <li key={a.agreement_id} className="rounded-md border border-line bg-s1 p-3">
              <details>
                <summary className="cursor-pointer text-[14px] font-medium text-accent-text underline-offset-2 hover:underline">
                  {a.title}
                  <span className="ml-2 text-[12px] font-normal text-muted">
                    Version {a.version}
                  </span>
                </summary>
                {/* Plain text from the API, never rendered as HTML. */}
                <div className="mt-2 max-h-64 overflow-auto text-[13px] whitespace-pre-wrap text-text-2">
                  {a.document_content}
                </div>
              </details>
            </li>
          ))}
        </ul>
      )}

      {enable.isError && (
        <Callout tone="loss" role="alert">
          {toAppError(enable.error).message}
        </Callout>
      )}

      <div className="flex items-center gap-2">
        <Button variant="primary" size="lg" disabled={!canEnable} onClick={onEnable}>
          {enable.isPending ? "Enabling…" : "Enable"}
        </Button>
        <Button variant="secondary" size="lg" onClick={showChat}>
          Not now
        </Button>
      </div>
    </section>
  );
}

/** Settings › Omni: access status and "Turn off Omni access" (`omni_opt_out`). */
export function OmniAccessSetting() {
  const status = useOmniEntitlement();
  const optOut = useOptOutOmni();
  const showConsent = useOmniStore((s) => s.showConsent);

  if (status.isPending) return <Skeleton w={240} h={20} />;
  if (status.isError) {
    return <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />;
  }
  const enabled = status.data.enabled;
  return (
    <div className="flex flex-col items-start gap-3">
      <p className="text-[14px] text-text" role="status">
        Omni access to account data: <span className="font-semibold">{enabled ? "On" : "Off"}</span>
      </p>
      {enabled ? (
        <Button variant="secondary" disabled={optOut.isPending} onClick={() => optOut.mutate()}>
          {optOut.isPending ? "Turning off…" : "Turn off Omni access"}
        </Button>
      ) : (
        <Button variant="secondary" onClick={showConsent}>
          {REVIEW_AND_ENABLE}
        </Button>
      )}
      {optOut.isError && (
        <Callout tone="loss" role="alert">
          {toAppError(optOut.error).message}
        </Callout>
      )}
    </div>
  );
}
