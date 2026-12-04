//! The payment provider conformance suite of `adam-treasury-testkit`, against the vpay stand-in.

use adam_treasury_vpay::stand_in as support;

adam_treasury_testkit::payment_conformance!(support::fixture);
