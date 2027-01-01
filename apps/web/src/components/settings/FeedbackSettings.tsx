import { useGT } from "gt-react";
import { FeedbackDraft } from "../FeedbackDraft";
import { SettingsSection } from "./settingsLayout";

export function FeedbackSettings() {
  const gt = useGT();
  return (
    <SettingsSection
      id="feedback"
      title={gt`Feedback`}
      description={gt`Opening the link sends the preview to GitHub and may save it in browser history. The issue becomes public only when you submit it.`}
    >
      <FeedbackDraft />
    </SettingsSection>
  );
}
