import { createFileRoute } from "@tanstack/react-router";

import { ImportSettings } from "../components/settings/ImportSettings";

export const Route = createFileRoute("/_chat/settings/import")({
  component: ImportSettings,
});
