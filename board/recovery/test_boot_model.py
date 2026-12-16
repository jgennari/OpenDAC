"""Exercise the synthetic loader decisions without firmware or hardware."""

import unittest

from boot_model import (
    Application,
    Loader,
    Retry,
    Scenario,
    ServiceDecision,
    Stage,
    Step,
    Stop,
    trace_boot,
)


class BootModelTests(unittest.TestCase):
    def test_normal_start_with_unknown_secondary_configuration(self):
        trace = trace_boot(Scenario(
            Loader.REACHED,
            ServiceDecision.DECLINED,
            Application.STARTS,
            Application.EARLY_CRASH,
        ))
        self.assertEqual(trace.stop, Stop.APPLICATION_STARTED)
        self.assertEqual(trace.steps, (
            Step(Stage.BOOT_START),
            Step(Stage.SERVICE_CHECK),
            Step(Stage.LOAD, "primary"),
            Step(Stage.HANDOFF, "primary"),
            Step(Stage.APPLICATION, "primary"),
        ))

    def test_primary_rejection_can_lead_to_secondary_load(self):
        trace = trace_boot(Scenario(
            Loader.REACHED,
            ServiceDecision.DECLINED,
            Application.REJECTED,
            Application.STARTS,
            Retry.SECONDARY_CONFIGURED,
        ))
        self.assertEqual(trace.stop, Stop.APPLICATION_STARTED)
        self.assertEqual(trace.steps[2:], (
            Step(Stage.LOAD, "primary"),
            Step(Stage.LOAD, "secondary"),
            Step(Stage.HANDOFF, "secondary"),
            Step(Stage.APPLICATION, "secondary"),
        ))

    def test_rejected_primary_with_unknown_or_absent_secondary(self):
        cases = (
            (Retry.UNKNOWN, Stop.RETRY_UNKNOWN, (Step(Stage.LOAD, "primary"),)),
            (Retry.NO_SECONDARY, Stop.LOAD_FAILED, (
                Step(Stage.LOAD, "primary"), Step(Stage.LOADER_SPIN)
            )),
        )
        for retry, stop, steps in cases:
            with self.subTest(retry=retry):
                trace = trace_boot(Scenario(
                    Loader.REACHED,
                    ServiceDecision.DECLINED,
                    Application.REJECTED,
                    Application.STARTS,
                    retry,
                ))
                self.assertEqual(trace.stop, stop)
                self.assertEqual(trace.steps[2:], steps)

    def test_two_rejections_end_before_handoff(self):
        trace = trace_boot(Scenario(
            Loader.REACHED,
            ServiceDecision.DECLINED,
            Application.REJECTED,
            Application.REJECTED,
            Retry.SECONDARY_CONFIGURED,
        ))
        self.assertEqual(trace.stop, Stop.LOAD_FAILED)
        self.assertEqual(trace.last_stage, Stage.LOADER_SPIN)
        self.assertEqual(trace.steps[2:], (
            Step(Stage.LOAD, "primary"), Step(Stage.LOAD, "secondary"), Step(Stage.LOADER_SPIN)
        ))

    def test_handoff_then_crash_does_not_establish_retry(self):
        for secondary in (Application.EARLY_CRASH, Application.STARTS):
            with self.subTest(secondary=secondary):
                trace = trace_boot(Scenario(
                    Loader.REACHED,
                    ServiceDecision.DECLINED,
                    Application.EARLY_CRASH,
                    secondary,
                    Retry.SECONDARY_CONFIGURED,
                ))
                self.assertEqual(trace.stop, Stop.EARLY_CRASH)
                self.assertEqual(trace.last_stage, Stage.HANDOFF)
                self.assertEqual(trace.steps[2:], (
                    Step(Stage.LOAD, "primary"), Step(Stage.HANDOFF, "primary")
                ))

    def test_secondary_handoff_can_also_crash(self):
        trace = trace_boot(Scenario(
            Loader.REACHED,
            ServiceDecision.DECLINED,
            Application.REJECTED,
            Application.EARLY_CRASH,
            Retry.SECONDARY_CONFIGURED,
        ))
        self.assertEqual(trace.stop, Stop.EARLY_CRASH)
        self.assertEqual(trace.steps[-1], Step(Stage.HANDOFF, "secondary"))

    def test_service_path_precedes_either_application_load(self):
        trace = trace_boot(Scenario(
            Loader.REACHED,
            ServiceDecision.SELECTED,
            Application.EARLY_CRASH,
            Application.EARLY_CRASH,
            Retry.SECONDARY_CONFIGURED,
        ))
        self.assertEqual(trace.stop, Stop.SERVICE_SELECTED)
        self.assertEqual(trace.steps, (
            Step(Stage.BOOT_START), Step(Stage.SERVICE_CHECK), Step(Stage.SERVICE_PATH)
        ))

    def test_unknown_service_decision_ends_at_the_check(self):
        trace = trace_boot(Scenario(
            Loader.REACHED, ServiceDecision.UNKNOWN, Application.STARTS, Application.STARTS
        ))
        self.assertEqual(trace.stop, Stop.SERVICE_UNKNOWN)
        self.assertEqual(trace.steps, (Step(Stage.BOOT_START), Step(Stage.SERVICE_CHECK)))

    def test_service_requires_a_reachable_loader(self):
        for loader, stop in (
            (Loader.UNAVAILABLE, Stop.LOADER_UNAVAILABLE),
            (Loader.UNKNOWN, Stop.LOADER_UNKNOWN),
        ):
            with self.subTest(loader=loader):
                trace = trace_boot(Scenario(
                    loader, ServiceDecision.SELECTED, Application.STARTS, Application.STARTS
                ))
                self.assertEqual(trace.stop, stop)
                self.assertEqual(trace.steps, (Step(Stage.BOOT_START),))


if __name__ == "__main__":
    unittest.main()
