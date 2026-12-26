import { LiveStats } from "../components/LiveStats";
import { Results } from "../components/Results";
import { SearchForm } from "../components/SearchForm";
import { PageHeader } from "../components/ui";

export function Dashboard() {
  return (
    <>
      <PageHeader title="Wallet generator" text="Find an Algorand address that contains the text you want." />
      <div className="grid gap-5 @4xl:grid-cols-[372px_1fr]">
        <SearchForm />
        <LiveStats />
      </div>
      <Results />
    </>
  );
}
