"""Trace synthetic boot scenarios for the community-audited Nano loader."""

from dataclasses import dataclass
from enum import StrEnum


class Loader(StrEnum):
    REACHED = "reached"
    UNAVAILABLE = "unavailable"
    UNKNOWN = "unknown"


class ServiceDecision(StrEnum):
    SELECTED = "selected"
    DECLINED = "declined"
    UNKNOWN = "unknown"


class Retry(StrEnum):
    SECONDARY_CONFIGURED = "secondary configured"
    NO_SECONDARY = "no secondary"
    UNKNOWN = "unknown"


class Application(StrEnum):
    REJECTED = "rejected before handoff"
    EARLY_CRASH = "crashed after handoff"
    STARTS = "started"


class Stage(StrEnum):
    BOOT_START = "boot start"
    SERVICE_CHECK = "loader service decision"
    SERVICE_PATH = "loader service branch"
    LOAD = "application load"
    HANDOFF = "application handoff"
    APPLICATION = "application startup"
    LOADER_SPIN = "loader loop after load rejection"


class Stop(StrEnum):
    LOADER_UNAVAILABLE = "loader unavailable and earlier recovery unknown"
    LOADER_UNKNOWN = "loader reachability unknown"
    SERVICE_UNKNOWN = "service decision unknown"
    SERVICE_SELECTED = "service branch reached with transport and restore unverified"
    RETRY_UNKNOWN = "primary rejected with secondary configuration unknown"
    LOAD_FAILED = "load rejected with subsequent reset or recovery unknown"
    EARLY_CRASH = "early crash with subsequent reset or retry unknown"
    APPLICATION_STARTED = "application started in the model"


@dataclass(frozen=True)
class Scenario:
    loader: Loader
    service: ServiceDecision
    primary: Application
    secondary: Application
    retry: Retry = Retry.UNKNOWN


@dataclass(frozen=True)
class Step:
    stage: Stage
    region: str | None = None

    def __str__(self) -> str:
        return f"{self.stage} ({self.region})" if self.region else str(self.stage)


@dataclass(frozen=True)
class Trace:
    steps: tuple[Step, ...]
    stop: Stop

    @property
    def last_stage(self) -> Stage:
        return self.steps[-1].stage


def trace_boot(scenario: Scenario) -> Trace:
    """Trace one boot with synthetic inputs. End before any unknown reset."""
    steps = [Step(Stage.BOOT_START)]
    if scenario.loader is Loader.UNAVAILABLE:
        return Trace(tuple(steps), Stop.LOADER_UNAVAILABLE)
    if scenario.loader is Loader.UNKNOWN:
        return Trace(tuple(steps), Stop.LOADER_UNKNOWN)

    steps.append(Step(Stage.SERVICE_CHECK))
    if scenario.service is ServiceDecision.UNKNOWN:
        return Trace(tuple(steps), Stop.SERVICE_UNKNOWN)
    if scenario.service is ServiceDecision.SELECTED:
        steps.append(Step(Stage.SERVICE_PATH))
        return Trace(tuple(steps), Stop.SERVICE_SELECTED)

    regions = (("primary", scenario.primary), ("secondary", scenario.secondary))
    for region, outcome in regions:
        steps.append(Step(Stage.LOAD, region))
        if outcome is not Application.REJECTED:
            steps.append(Step(Stage.HANDOFF, region))
            if outcome is Application.EARLY_CRASH:
                return Trace(tuple(steps), Stop.EARLY_CRASH)
            steps.append(Step(Stage.APPLICATION, region))
            return Trace(tuple(steps), Stop.APPLICATION_STARTED)
        if region == "primary":
            if scenario.retry is Retry.UNKNOWN:
                return Trace(tuple(steps), Stop.RETRY_UNKNOWN)
            if scenario.retry is Retry.NO_SECONDARY:
                break
    steps.append(Step(Stage.LOADER_SPIN))
    return Trace(tuple(steps), Stop.LOAD_FAILED)


def main() -> None:
    ready = Loader.REACHED
    normal = ServiceDecision.DECLINED
    rejected = Application.REJECTED
    crash = Application.EARLY_CRASH
    starts = Application.STARTS
    secondary = Retry.SECONDARY_CONFIGURED
    scenarios = {
        "normal startup": Scenario(ready, normal, starts, starts),
        "primary rejected, secondary starts": Scenario(
            ready, normal, rejected, starts, secondary
        ),
        "primary rejected, retry unknown": Scenario(ready, normal, rejected, starts),
        "both loads rejected": Scenario(ready, normal, rejected, rejected, secondary),
        "both copies contain the same crashing application": Scenario(
            ready, normal, crash, crash, secondary
        ),
        "service selected with matching crashing copies": Scenario(
            ready, ServiceDecision.SELECTED, crash, crash, secondary
        ),
        "loader unavailable": Scenario(Loader.UNAVAILABLE, ServiceDecision.UNKNOWN, crash, crash),
    }
    print("Synthetic traces for one boot")
    for name, scenario in scenarios.items():
        trace = trace_boot(scenario)
        print(f"{name}\n  {' -> '.join(map(str, trace.steps))}\n  Stop — {trace.stop}")


if __name__ == "__main__":
    main()
