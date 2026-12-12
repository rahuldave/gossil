//! Check the planned-change record codec against the worked examples and the acceptance cases
//! of record-encoding.md (ENC-T01, ENC-T03 to ENC-T07, ENC-T12 and ENC-T15).
use gossil::change_record::{
    Allowance, Backend, Carrier, CarrierError, ChangeDone, ChangePoint, ChangeVersion,
    CommitAlgorithm, CommitRef, CompartmentDeclaration, EntityId, EntityState, ImplementsLink,
    LogicalChange, MAX_PAYLOAD, Member, NotCarrier, ObjectFormat, PlannedForLink, ReadOutcome,
    Record, RecordKind, RecordRef, Role, Scope, Source, carrier_bytes, carrier_hash,
    check_carrier_for, encode, encode_checked, parse_carrier, payload_hash, read, read_with,
};
use gossil::native_date::NativeDate;

/// One worked example of ENC-11, with the payload, its hash, the carrier and its hash.
struct Example {
    /// The payload bytes.
    payload: &'static str,
    /// The SHA3-256 name of the payload.
    payload_hash: &'static str,
    /// The carrier bytes.
    carrier: &'static str,
    /// The SHA3-256 name of the carrier.
    carrier_hash: &'static str,
    /// The time of the D card.
    date: &'static str,
}

/// The example "compartment" of ENC-11.
const COMPARTMENT: Example = Example {
    payload: r#"{"anchor_commits":["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"],"backend":"git","object_format":"sha1","record_kind":"compartment","registry":{"key":"rwllwkpxzzrvtwsztuowvxrsrzqwslny","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"be559c854d6e2aad4ebbd0c6d548d393c5f96e75"},"role":"code","schema_version":1}"#,
    payload_hash: "0cfc65a81a3a7de86f8061e75b302ef1033d65efa203ab82191a6bee14a543da",
    carrier: "A gossil-compartment-0cfc65a81a3a7de86f8061e75b302ef1033d65efa203ab82191a6bee14a543da.json be559c854d6e2aad4ebbd0c6d548d393c5f96e75 0cfc65a81a3a7de86f8061e75b302ef1033d65efa203ab82191a6bee14a543da\nD 2026-11-22T12:00:01.000000000\nU alice\nZ 0b5c5c5ed39d046d9d817d9aacbe20bb\n",
    carrier_hash: "9b622ab031fe92110e845dca52d8857bed20f3fd86b94e01568edca87eb0b17f",
    date: "2026-11-22T12:00:01.000000000",
};
/// The example "logical_change, change A" of ENC-11.
const LOGICAL_CHANGE_CHANGE_A: Example = Example {
    payload: r#"{"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"entity_state":{"alias_groups":[["6ef9394655747d42a655ad912bbf5c4a965e648cb64eee382e9f9732773c14b4"]],"comparison_algorithm":"sha3-256-bytes-v1","contributor_ids":["6ef9394655747d42a655ad912bbf5c4a965e648cb64eee382e9f9732773c14b4"],"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","projection_version":"gest-ticket-v1","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","scope":"combined","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"planned_base":null,"record_kind":"logical_change","schema_version":1,"source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"},"supersedes":[]}"#,
    payload_hash: "5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd",
    carrier: "A gossil-logical_change-5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd\nD 2026-11-22T12:00:02.000000000\nU alice\nZ c920e3e7e7ed20c571d980b9f1533b6a\n",
    carrier_hash: "65956e2b7c1049630c1b165a6c440d490e9dfe1e7cab9be5ba1adae0f2f171f5",
    date: "2026-11-22T12:00:02.000000000",
};
/// The example "logical_change, change B" of ENC-11.
const LOGICAL_CHANGE_CHANGE_B: Example = Example {
    payload: r#"{"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"entity_state":{"alias_groups":[["8072799da537901b73929a7552bcdf8e76e7d9abfc6cfbf38ea3aba3b7820337"]],"comparison_algorithm":"sha3-256-bytes-v1","contributor_ids":["8072799da537901b73929a7552bcdf8e76e7d9abfc6cfbf38ea3aba3b7820337"],"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","projection_version":"gest-ticket-v1","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","scope":"combined","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"planned_base":[{"algorithm":"sha1","oid":"fb2d98787303e00f3b21ea4ff07fe1e33fbc7291","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}],"record_kind":"logical_change","schema_version":1,"source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"},"supersedes":[]}"#,
    payload_hash: "72f6cfd73a9a6e663d2c35cb6f6b75e459bd5275234b58c2c38fa5024f6429cf",
    carrier: "A gossil-logical_change-72f6cfd73a9a6e663d2c35cb6f6b75e459bd5275234b58c2c38fa5024f6429cf.json ad77224d67e803e103337b166af8e49560c2be07 72f6cfd73a9a6e663d2c35cb6f6b75e459bd5275234b58c2c38fa5024f6429cf\nD 2026-11-22T12:00:03.000000000\nU alice\nZ 40eeabdddfed5d6c6a92d1f0510f0de5\n",
    carrier_hash: "6092f0266510215be0ced9794e5076f8a84cc0681ffd0970d301e2f41b38f494",
    date: "2026-11-22T12:00:03.000000000",
};
/// The example "change_relation, depends_on" of ENC-11.
const CHANGE_RELATION_DEPENDS_ON: Example = Example {
    payload: r#"{"active":true,"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"record_kind":"change_relation","relation_id":"npzlponoznwvszywvnrzswwrklyqqwmz","role":"depends_on","schema_version":1,"supersedes":[],"target_change":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"}}"#,
    payload_hash: "3f4d5282ff4bb836c26351e234c2290404933219de01ee3fd845613aa943e571",
    carrier: "A gossil-change_relation-3f4d5282ff4bb836c26351e234c2290404933219de01ee3fd845613aa943e571.json ad77224d67e803e103337b166af8e49560c2be07 3f4d5282ff4bb836c26351e234c2290404933219de01ee3fd845613aa943e571\nD 2026-11-22T12:00:04.000000000\nU alice\nZ 7051a03729bfbc84d648f3bdefa3995f\n",
    carrier_hash: "9b44f7590286aaf41f1c3832c0a6d8e383b9647881f9dad2cb058de48d027976",
    date: "2026-11-22T12:00:04.000000000",
};
/// The example "change_relation, planned_parent" of ENC-11.
const CHANGE_RELATION_PLANNED_PARENT: Example = Example {
    payload: r#"{"active":true,"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"record_kind":"change_relation","relation_id":"txkmwnrrooopsxpokwoxmtmwzqnlmxyr","role":"planned_parent","schema_version":1,"supersedes":[],"target_change":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"}}"#,
    payload_hash: "e951f26f6a8432fc89532f1d36203cf06724284876ccee55a9e2a457e497d457",
    carrier: "A gossil-change_relation-e951f26f6a8432fc89532f1d36203cf06724284876ccee55a9e2a457e497d457.json ad77224d67e803e103337b166af8e49560c2be07 e951f26f6a8432fc89532f1d36203cf06724284876ccee55a9e2a457e497d457\nD 2026-11-22T12:00:05.000000000\nU alice\nZ cdef19d17b3a79b2d47bd2af002bc8a1\n",
    carrier_hash: "25b17d028493a815ec5be59bf81e44b2ff03cdf9ad4c8b0f4b78582612786e55",
    date: "2026-11-22T12:00:05.000000000",
};
/// The example "issue_change_link, planned_for" of ENC-11.
const ISSUE_CHANGE_LINK_PLANNED_FOR: Example = Example {
    payload: r#"{"active":true,"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"declaration":{"carrier":"65956e2b7c1049630c1b165a6c440d490e9dfe1e7cab9be5ba1adae0f2f171f5","payload":"5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd"},"issue":{"key":"kxoowtwskzlprnyyuspqzyrluksvttop","kind":"task","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"4647de89e806bc52842f9fdd7224e5ebd25b6b5c"},"issue_state":{"alias_groups":[["7c8f5664027fcc17152272ec924358a2f15c7c830a7b511159a5c39aaf82aba8"]],"comparison_algorithm":"sha3-256-bytes-v1","contributor_ids":["7c8f5664027fcc17152272ec924358a2f15c7c830a7b511159a5c39aaf82aba8"],"key":"kxoowtwskzlprnyyuspqzyrluksvttop","kind":"task","projection_version":"gest-ticket-v1","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","scope":"combined","ticket_uuid":"4647de89e806bc52842f9fdd7224e5ebd25b6b5c"},"record_kind":"issue_change_link","relation_id":"knomyunqurvswprwxrlntykzkpwvkrto","role":"planned_for","schema_version":1,"supersedes":[],"versions":[]}"#,
    payload_hash: "814415a22d3901089426e9500f8cae15f130600470d3822e74793c6b774d0a72",
    carrier: "A gossil-issue_change_link-814415a22d3901089426e9500f8cae15f130600470d3822e74793c6b774d0a72.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 814415a22d3901089426e9500f8cae15f130600470d3822e74793c6b774d0a72\nD 2026-11-22T12:00:06.000000000\nU alice\nZ 9b9a6e5feeba9a7e1fb571a7ab0d7efc\n",
    carrier_hash: "d10682fa6df2b2d3dbef79e29664fd275ff099a6cd54585596215f12d1626d17",
    date: "2026-11-22T12:00:06.000000000",
};
/// The example "change_version, bound" of ENC-11.
const CHANGE_VERSION_BOUND: Example = Example {
    payload: r#"{"actual_parents":[{"algorithm":"sha1","oid":"fb2d98787303e00f3b21ea4ff07fe1e33fbc7291","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}],"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"commit":{"algorithm":"sha1","oid":"09a6cb24f350209e6174543265c588f612e60a65","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"external_change":null,"record_kind":"change_version","resolution":null,"schema_version":1,"supersedes":[]}"#,
    payload_hash: "fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f",
    carrier: "A gossil-change_version-fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f\nD 2026-11-22T12:00:07.000000000\nU alice\nZ 8deb1f2d5688fc7c135d0a8abc1ec44a\n",
    carrier_hash: "e95ad3db1213a2aba75e5d3ff36950231a2cfc8b639c9f8027575e53976b2b5a",
    date: "2026-11-22T12:00:07.000000000",
};
/// The example "change_version, after amend" of ENC-11.
const CHANGE_VERSION_AFTER_AMEND: Example = Example {
    payload: r#"{"actual_parents":[{"algorithm":"sha1","oid":"fb2d98787303e00f3b21ea4ff07fe1e33fbc7291","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}],"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"commit":{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"external_change":null,"record_kind":"change_version","resolution":null,"schema_version":1,"supersedes":[{"carrier":"e95ad3db1213a2aba75e5d3ff36950231a2cfc8b639c9f8027575e53976b2b5a","payload":"fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f"}]}"#,
    payload_hash: "b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae",
    carrier: "A gossil-change_version-b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae\nD 2026-11-22T12:00:08.000000000\nU alice\nZ 5ef3513164bcb2e6f9637452e7c10e49\n",
    carrier_hash: "ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3",
    date: "2026-11-22T12:00:08.000000000",
};
/// The example "change_resolution, change B" of ENC-11.
const CHANGE_RESOLUTION_CHANGE_B: Example = Example {
    payload: r#"{"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"declaration":{"carrier":"6092f0266510215be0ced9794e5076f8a84cc0681ffd0970d301e2f41b38f494","payload":"72f6cfd73a9a6e663d2c35cb6f6b75e459bd5275234b58c2c38fa5024f6429cf"},"deviations":[{"reason":"Base moved to A's amend:\t\"main\", café","relation":null,"replacement":[{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}]}],"expected_declarations":[{"carrier":"6092f0266510215be0ced9794e5076f8a84cc0681ffd0970d301e2f41b38f494","payload":"72f6cfd73a9a6e663d2c35cb6f6b75e459bd5275234b58c2c38fa5024f6429cf"},{"carrier":"65956e2b7c1049630c1b165a6c440d490e9dfe1e7cab9be5ba1adae0f2f171f5","payload":"5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd"}],"expected_relations":[{"carrier":"25b17d028493a815ec5be59bf81e44b2ff03cdf9ad4c8b0f4b78582612786e55","payload":"e951f26f6a8432fc89532f1d36203cf06724284876ccee55a9e2a457e497d457"},{"carrier":"9b44f7590286aaf41f1c3832c0a6d8e383b9647881f9dad2cb058de48d027976","payload":"3f4d5282ff4bb836c26351e234c2290404933219de01ee3fd845613aa943e571"}],"expected_versions":[{"carrier":"e95ad3db1213a2aba75e5d3ff36950231a2cfc8b639c9f8027575e53976b2b5a","payload":"fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f"},{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}],"parent_bindings":[{"commit":{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"relation":{"carrier":"25b17d028493a815ec5be59bf81e44b2ff03cdf9ad4c8b0f4b78582612786e55","payload":"e951f26f6a8432fc89532f1d36203cf06724284876ccee55a9e2a457e497d457"},"version":{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}}],"prerequisite_bindings":[{"commit":{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"relation":{"carrier":"9b44f7590286aaf41f1c3832c0a6d8e383b9647881f9dad2cb058de48d027976","payload":"3f4d5282ff4bb836c26351e234c2290404933219de01ee3fd845613aa943e571"},"version":{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}}],"record_kind":"change_resolution","schema_version":1,"selected_base":[{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}]}"#,
    payload_hash: "2438f73fe94c614f46dfa212a55b90d2c59271d70bc16c5d732bea4823b40281",
    carrier: "A gossil-change_resolution-2438f73fe94c614f46dfa212a55b90d2c59271d70bc16c5d732bea4823b40281.json ad77224d67e803e103337b166af8e49560c2be07 2438f73fe94c614f46dfa212a55b90d2c59271d70bc16c5d732bea4823b40281\nD 2026-11-22T12:00:09.000000000\nU alice\nZ db013cdd5fb27f777c6c73c814473e4b\n",
    carrier_hash: "eb0ffc008ac9561619808ef0fbd9f55c3e053c4b06b45bd2ed0cd1644de0ba64",
    date: "2026-11-22T12:00:09.000000000",
};
/// The example "change_version, change B" of ENC-11.
const CHANGE_VERSION_CHANGE_B: Example = Example {
    payload: r#"{"actual_parents":[{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}],"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"commit":{"algorithm":"sha1","oid":"340b857972beb75e685e947ceafb20ee13aea54b","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"external_change":null,"record_kind":"change_version","resolution":{"carrier":"eb0ffc008ac9561619808ef0fbd9f55c3e053c4b06b45bd2ed0cd1644de0ba64","payload":"2438f73fe94c614f46dfa212a55b90d2c59271d70bc16c5d732bea4823b40281"},"schema_version":1,"supersedes":[]}"#,
    payload_hash: "f959777261f7fa072a99f657ee38c50ec1dfb908f5abbe5be248612af6cccd87",
    carrier: "A gossil-change_version-f959777261f7fa072a99f657ee38c50ec1dfb908f5abbe5be248612af6cccd87.json ad77224d67e803e103337b166af8e49560c2be07 f959777261f7fa072a99f657ee38c50ec1dfb908f5abbe5be248612af6cccd87\nD 2026-11-22T12:00:10.000000000\nU alice\nZ 63760342facd9e23b64633c62e16c0c9\n",
    carrier_hash: "b01eefe4e5b370520d4e69170f5f6111b4519b66ce130b4b5ac77443125a0e71",
    date: "2026-11-22T12:00:10.000000000",
};
/// The example "change_lineage" of ENC-11.
const CHANGE_LINEAGE: Example = Example {
    payload: r#"{"change_id":{"key":"tzplzrzrwkzuqnlqntuuyttuwusznvnk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"ad77224d67e803e103337b166af8e49560c2be07"},"operation":"replace","record_kind":"change_lineage","results":[{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}],"schema_version":1,"sources":[{"carrier":"b01eefe4e5b370520d4e69170f5f6111b4519b66ce130b4b5ac77443125a0e71","payload":"f959777261f7fa072a99f657ee38c50ec1dfb908f5abbe5be248612af6cccd87"}]}"#,
    payload_hash: "7484f2d25df96eca59e28f11633579fc55e0ef871415611342fd8e0e63189bfd",
    carrier: "A gossil-change_lineage-7484f2d25df96eca59e28f11633579fc55e0ef871415611342fd8e0e63189bfd.json ad77224d67e803e103337b166af8e49560c2be07 7484f2d25df96eca59e28f11633579fc55e0ef871415611342fd8e0e63189bfd\nD 2026-11-22T12:00:11.000000000\nU alice\nZ 3b56fda8c3e7f125215db201b785f07e\n",
    carrier_hash: "dede72f192daa0b1c6bb2f2d5b2493d926a281da6ee5d1ed90f3f0193f12fdeb",
    date: "2026-11-22T12:00:11.000000000",
};
/// The example "change_done" of ENC-11.
const CHANGE_DONE: Example = Example {
    payload: r#"{"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"record_kind":"change_done","schema_version":1,"supersedes":[],"versions":[{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}]}"#,
    payload_hash: "89b6f4d3dbcc9de23adc70828bcb37289dbcd8b670e6aa1942ddaa40b0fc926e",
    carrier: "A gossil-change_done-89b6f4d3dbcc9de23adc70828bcb37289dbcd8b670e6aa1942ddaa40b0fc926e.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 89b6f4d3dbcc9de23adc70828bcb37289dbcd8b670e6aa1942ddaa40b0fc926e\nD 2026-11-22T12:00:12.000000000\nU alice\nZ f449a10f8f2a06c5854206a62f1e6b57\n",
    carrier_hash: "937099fda68a9306336878283497c2b4100e7a91299c65ae1f8e890470f6acb7",
    date: "2026-11-22T12:00:12.000000000",
};
/// The example "issue_change_link, implements" of ENC-11.
const ISSUE_CHANGE_LINK_IMPLEMENTS: Example = Example {
    payload: r#"{"active":true,"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"declaration":null,"issue":{"key":"kxoowtwskzlprnyyuspqzyrluksvttop","kind":"task","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"4647de89e806bc52842f9fdd7224e5ebd25b6b5c"},"issue_state":{"alias_groups":[["f1be40892dd05117729f6b666cbdbf504de0965c5dc8a06b9b6b3b3c4421d5bb"]],"comparison_algorithm":"sha3-256-bytes-v1","contributor_ids":["f1be40892dd05117729f6b666cbdbf504de0965c5dc8a06b9b6b3b3c4421d5bb"],"key":"kxoowtwskzlprnyyuspqzyrluksvttop","kind":"task","projection_version":"gest-ticket-v1","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","scope":"combined","ticket_uuid":"4647de89e806bc52842f9fdd7224e5ebd25b6b5c"},"record_kind":"issue_change_link","relation_id":"vovsuywwzrusynslzvqxsmwxkrukrtuw","role":"implements","schema_version":1,"supersedes":[],"versions":[{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}]}"#,
    payload_hash: "5117d9274505fd104f4a195e2fe2f8ed96486f501536860ba3066475917e8e82",
    carrier: "A gossil-issue_change_link-5117d9274505fd104f4a195e2fe2f8ed96486f501536860ba3066475917e8e82.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 5117d9274505fd104f4a195e2fe2f8ed96486f501536860ba3066475917e8e82\nD 2026-11-22T12:00:13.000000000\nU alice\nZ a819725e1a8851cf4026de4abecd5dc4\n",
    carrier_hash: "4b6e8f928ea9d5dd60833b9f1ec36fc31759182d12c30b542402bd8dbaf6ea36",
    date: "2026-11-22T12:00:13.000000000",
};
/// The example "change_landing" of ENC-11.
const CHANGE_LANDING: Example = Example {
    payload: r#"{"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"destination":{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}},"destination_ref":"refs/heads/main","implementation":{"carrier":"937099fda68a9306336878283497c2b4100e7a91299c65ae1f8e890470f6acb7","payload":"89b6f4d3dbcc9de23adc70828bcb37289dbcd8b670e6aa1942ddaa40b0fc926e"},"method":"fast_forward","record_kind":"change_landing","results":[{"algorithm":"sha1","oid":"d48e4229c9481201bba31f985ef40295fab98f0d","source_repository":{"backend":"git","repository_id":"rwllwkpxzzrvtwsztuowvxrsrzqwslny"}}],"schema_version":1}"#,
    payload_hash: "94c33ceab77b1960384614cfe5a84c804b56871a3bcd5f7efa81b1ea29535792",
    carrier: "A gossil-change_landing-94c33ceab77b1960384614cfe5a84c804b56871a3bcd5f7efa81b1ea29535792.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 94c33ceab77b1960384614cfe5a84c804b56871a3bcd5f7efa81b1ea29535792\nD 2026-11-22T12:00:14.000000000\nU alice\nZ 04869d898b23e067af69174e033e73f3\n",
    carrier_hash: "01dda7a717ffe37233bf625ef8dcd9c6a1717d3f995f4c9facb204668f07c4f6",
    date: "2026-11-22T12:00:14.000000000",
};
/// The example "change_point" of ENC-11.
const CHANGE_POINT: Example = Example {
    payload: r#"{"active":true,"change_id":{"key":"wopozumnxsmrtmnwrqyqvpxlrzumxxsk","kind":"artifact","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","ticket_uuid":"f7a7e06d7c1c400911d31690a8ff606eb0ecc1be"},"members":[{"compartment":null,"kind":"version","ref":{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}},{"compartment":{"id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","store":"native"},"kind":"checkin","ref":"c9c48755c70a604344f2b21279020a7421eac36f1a8614399fa0bff5b6591283"},{"compartment":{"id":"vksqkytxwxypnxvlmknoqrqoksxpzxxm","store":"gest"},"kind":"state","ref":{"alias_groups":[["830763f6d4cd6ac6489a844e8cd7747cbaddbf96fb0a3edd6f5b76159fc568f9"]],"comparison_algorithm":"sha3-256-bytes-v1","contributor_ids":["830763f6d4cd6ac6489a844e8cd7747cbaddbf96fb0a3edd6f5b76159fc568f9"],"key":"kxoowtwskzlprnyyuspqzyrluksvttop","kind":"task","projection_version":"gest-ticket-v1","repository_id":"59d8ab06760e052c946d1857b7ac44f1e3de7e0d","scope":"combined","ticket_uuid":"4647de89e806bc52842f9fdd7224e5ebd25b6b5c"}}],"record_kind":"change_point","relation_id":"upxzzyuzrppvyoyuurktuuskpnytymyq","schema_version":1,"supersedes":[]}"#,
    payload_hash: "402c0c11a51496d4d2d3045d79b571201942080c0d51a37186e037d1919326c6",
    carrier: "A gossil-change_point-402c0c11a51496d4d2d3045d79b571201942080c0d51a37186e037d1919326c6.json f7a7e06d7c1c400911d31690a8ff606eb0ecc1be 402c0c11a51496d4d2d3045d79b571201942080c0d51a37186e037d1919326c6\nD 2026-11-22T12:00:15.000000000\nU alice\nZ f4ca98e6e4e6e6865b074a15cf0d82d0\n",
    carrier_hash: "ff7e4b4f312fcd7d9b67701999c2b98d8fb66692f28ecefd488dc8ffba44406a",
    date: "2026-11-22T12:00:15.000000000",
};

/// The host project code of the examples.
const HOST: &str = "59d8ab06760e052c946d1857b7ac44f1e3de7e0d";
/// The registry ID of the examples.
const REGISTRY: &str = "rwllwkpxzzrvtwsztuowvxrsrzqwslny";
/// The K of the registry entry.
const REGISTRY_K: &str = "be559c854d6e2aad4ebbd0c6d548d393c5f96e75";
/// The key of change A.
const A: &str = "wopozumnxsmrtmnwrqyqvpxlrzumxxsk";
/// The K of change A.
const A_K: &str = "f7a7e06d7c1c400911d31690a8ff606eb0ecc1be";
/// The key of change B.
const B: &str = "tzplzrzrwkzuqnlqntuuyttuwusznvnk";
/// The K of change B.
const B_K: &str = "ad77224d67e803e103337b166af8e49560c2be07";
/// The key of the issue.
const ISSUE: &str = "kxoowtwskzlprnyyuspqzyrluksvttop";
/// The K of the issue.
const ISSUE_K: &str = "4647de89e806bc52842f9fdd7224e5ebd25b6b5c";
/// A SHA3-256 name that no example uses.
const OTHER64: &str = "1111111111111111111111111111111111111111111111111111111111111111";
/// A SHA1 name that no example uses.
const OTHER40: &str = "2222222222222222222222222222222222222222";

/// Make an entity identity.
fn id(key: &str, k: &str) -> EntityId {
    EntityId {
        key: key.to_owned(),
        repository_id: HOST.to_owned(),
        ticket_uuid: k.to_owned(),
    }
}

/// Make a combined entity state with one contributor.
fn state(key: &str, k: &str, name: &str) -> EntityState {
    EntityState {
        repository_id: HOST.to_owned(),
        key: key.to_owned(),
        ticket_uuid: k.to_owned(),
        contributor_ids: vec![name.to_owned()],
        alias_groups: vec![vec![name.to_owned()]],
        scope: Scope::Combined,
    }
}

/// Make a record reference.
fn reference(carrier: &str, payload: &str) -> RecordRef {
    RecordRef {
        carrier: carrier.to_owned(),
        payload: payload.to_owned(),
    }
}

/// Make the Git source of the examples.
fn git() -> Source {
    Source {
        backend: Backend::Git,
        repository_id: REGISTRY.to_owned(),
    }
}

/// Make a SHA1 commit of the Git source.
fn sha1(oid: &str) -> CommitRef {
    CommitRef {
        algorithm: CommitAlgorithm::Sha1,
        oid: oid.to_owned(),
        source_repository: git(),
    }
}

/// The declaration of the registry entry.
fn compartment() -> Record {
    Record::Compartment(CompartmentDeclaration {
        registry: id(REGISTRY, REGISTRY_K),
        backend: Backend::Git,
        role: Role::Code,
        object_format: Some(ObjectFormat::Sha1),
        anchor_commits: vec!["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291".to_owned()],
    })
}

/// The declaration of change A.
fn logical_change_a() -> Record {
    Record::LogicalChange(LogicalChange {
        change_id: id(A, A_K),
        entity_state: state(
            A,
            A_K,
            "6ef9394655747d42a655ad912bbf5c4a965e648cb64eee382e9f9732773c14b4",
        ),
        source_repository: Some(git()),
        planned_base: None,
        supersedes: vec![],
    })
}

/// The declaration of change B.
fn logical_change_b() -> Record {
    Record::LogicalChange(LogicalChange {
        change_id: id(B, B_K),
        entity_state: state(
            B,
            B_K,
            "8072799da537901b73929a7552bcdf8e76e7d9abfc6cfbf38ea3aba3b7820337",
        ),
        source_repository: Some(git()),
        planned_base: Some(vec![sha1("fb2d98787303e00f3b21ea4ff07fe1e33fbc7291")]),
        supersedes: vec![],
    })
}

/// The `planned_for` link of the issue to change A.
fn planned_for() -> Record {
    Record::PlannedFor(PlannedForLink {
        change_id: id(A, A_K),
        relation_id: "knomyunqurvswprwxrlntykzkpwvkrto".to_owned(),
        issue: id(ISSUE, ISSUE_K),
        issue_state: state(
            ISSUE,
            ISSUE_K,
            "7c8f5664027fcc17152272ec924358a2f15c7c830a7b511159a5c39aaf82aba8",
        ),
        declaration: reference(
            "65956e2b7c1049630c1b165a6c440d490e9dfe1e7cab9be5ba1adae0f2f171f5",
            "5aa2d0b114324086c67470090e80ed4c5b9b8c4e47f7bd550f0f196dbce518fd",
        ),
        active: true,
        supersedes: vec![],
    })
}

/// The bound version of change A.
fn version_bound() -> Record {
    Record::ChangeVersion(ChangeVersion {
        change_id: id(A, A_K),
        resolution: None,
        commit: sha1("09a6cb24f350209e6174543265c588f612e60a65"),
        actual_parents: vec![sha1("fb2d98787303e00f3b21ea4ff07fe1e33fbc7291")],
        supersedes: vec![],
    })
}

/// The version of change A after the amend.
fn version_amend() -> Record {
    Record::ChangeVersion(ChangeVersion {
        change_id: id(A, A_K),
        resolution: None,
        commit: sha1("d48e4229c9481201bba31f985ef40295fab98f0d"),
        actual_parents: vec![sha1("fb2d98787303e00f3b21ea4ff07fe1e33fbc7291")],
        supersedes: vec![reference(
            "e95ad3db1213a2aba75e5d3ff36950231a2cfc8b639c9f8027575e53976b2b5a",
            "fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f",
        )],
    })
}

/// The version of change B.
fn version_b() -> Record {
    Record::ChangeVersion(ChangeVersion {
        change_id: id(B, B_K),
        resolution: Some(reference(
            "eb0ffc008ac9561619808ef0fbd9f55c3e053c4b06b45bd2ed0cd1644de0ba64",
            "2438f73fe94c614f46dfa212a55b90d2c59271d70bc16c5d732bea4823b40281",
        )),
        commit: sha1("340b857972beb75e685e947ceafb20ee13aea54b"),
        actual_parents: vec![sha1("d48e4229c9481201bba31f985ef40295fab98f0d")],
        supersedes: vec![],
    })
}

/// The members of the point, in an order other than the canonical one.
fn point_members() -> Vec<Member> {
    vec![
        Member::State {
            project: "vksqkytxwxypnxvlmknoqrqoksxpzxxm".to_owned(),
            state: state(
                ISSUE,
                ISSUE_K,
                "830763f6d4cd6ac6489a844e8cd7747cbaddbf96fb0a3edd6f5b76159fc568f9",
            ),
        },
        Member::Checkin {
            compartment: HOST.to_owned(),
            checkin: "c9c48755c70a604344f2b21279020a7421eac36f1a8614399fa0bff5b6591283".to_owned(),
        },
        Member::Version(reference(
            "ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3",
            "b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae",
        )),
    ]
}

/// The point of change A.
fn point() -> Record {
    Record::ChangePoint(ChangePoint {
        change_id: id(A, A_K),
        relation_id: "upxzzyuzrppvyoyuurktuuskpnytymyq".to_owned(),
        members: point_members(),
        active: true,
        supersedes: vec![],
    })
}

/// The finished version of the done mark and the `implements` link of change A.
fn finished() -> RecordRef {
    reference(
        "ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3",
        "b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae",
    )
}

/// The done mark of change A.
fn done() -> Record {
    Record::ChangeDone(ChangeDone {
        change_id: id(A, A_K),
        versions: vec![finished()],
    })
}

/// The `implements` link of the issue to the finished version of change A.
fn implements() -> Record {
    Record::Implements(ImplementsLink {
        change_id: id(A, A_K),
        relation_id: "vovsuywwzrusynslzvqxsmwxkrukrtuw".to_owned(),
        issue: id(ISSUE, ISSUE_K),
        issue_state: state(
            ISSUE,
            ISSUE_K,
            "f1be40892dd05117729f6b666cbdbf504de0965c5dc8a06b9b6b3b3c4421d5bb",
        ),
        versions: vec![finished()],
        active: true,
        supersedes: vec![],
    })
}

/// Each built example with its typed value.
fn built() -> Vec<(Example, Record)> {
    vec![
        (COMPARTMENT, compartment()),
        (LOGICAL_CHANGE_CHANGE_A, logical_change_a()),
        (LOGICAL_CHANGE_CHANGE_B, logical_change_b()),
        (ISSUE_CHANGE_LINK_PLANNED_FOR, planned_for()),
        (CHANGE_VERSION_BOUND, version_bound()),
        (CHANGE_VERSION_AFTER_AMEND, version_amend()),
        (CHANGE_VERSION_CHANGE_B, version_b()),
        (CHANGE_POINT, point()),
        (CHANGE_DONE, done()),
        (ISSUE_CHANGE_LINK_IMPLEMENTS, implements()),
    ]
}

/// Each example of a kind or role that this build does not read.
fn unbuilt() -> Vec<Example> {
    vec![
        CHANGE_RELATION_DEPENDS_ON,
        CHANGE_RELATION_PLANNED_PARENT,
        CHANGE_RESOLUTION_CHANGE_B,
        CHANGE_LINEAGE,
        CHANGE_LANDING,
    ]
}

/// Give the record that a read admits, or fail.
fn valid(bytes: &[u8]) -> Record {
    match read(bytes) {
        ReadOutcome::Valid(record) => *record,
        other => panic!("{other:?} for {}", String::from_utf8_lossy(bytes)),
    }
}

/// Assert that a read gives the outcome of the given class with the given words.
fn assert_outcome(bytes: &[u8], unsupported: bool, words: &str) {
    let outcome = read(bytes);
    let diagnostic = match (&outcome, unsupported) {
        (ReadOutcome::Unsupported(diagnostic), true)
        | (ReadOutcome::Invalid(diagnostic), false) => diagnostic,
        _ => panic!("{outcome:?} for {}", String::from_utf8_lossy(bytes)),
    };
    assert!(
        diagnostic.contains(words),
        "{diagnostic:?} lacks {words:?} for {}",
        String::from_utf8_lossy(bytes)
    );
}

/// Replace the occurrence with the given index, counted from 0, and fail when there is none.
fn replace_nth(text: &str, from: &str, to: &str, index: usize) -> String {
    let (at, _) = text
        .match_indices(from)
        .nth(index)
        .unwrap_or_else(|| panic!("{from:?} occurs fewer than {} times", index + 1));
    format!("{}{to}{}", &text[..at], &text[at + from.len()..])
}

/// Replace the text from the start marker up to the end marker, which stays.
fn splice(text: &str, start: &str, end: &str, to: &str) -> String {
    let from = text.find(start).expect("start marker");
    let until = from + text[from..].find(end).expect("end marker");
    format!("{}{to}{}", &text[..from], &text[until..])
}

/// Parse a D card time of the examples.
fn date(text: &str) -> NativeDate {
    NativeDate::parse(text.as_bytes()).expect("a valid date")
}

/// Append a correct Z card to carrier cards.
fn with_z(cards: &str) -> Vec<u8> {
    let checksum = gossil::content_hash::hex(&gossil::artifact_checksum::md5(cards.as_bytes()));
    format!("{cards}Z {checksum}\n").into_bytes()
}

/// Give the cards of a carrier before its Z card.
fn cards(carrier: &str) -> &str {
    &carrier[..carrier.find("Z ").expect("a Z card")]
}

/// ENC-T01: each example value encodes to the bytes and both hashes of the page, and reads back.
#[test]
fn each_built_example_encodes_to_the_bytes_and_hashes_of_the_page() {
    for (example, record) in built() {
        let payload = encode(&record);
        assert_eq!(String::from_utf8_lossy(&payload), example.payload);
        assert_eq!(encode_checked(&record), Ok(payload.clone()));
        assert_eq!(payload_hash(&payload), example.payload_hash);
        let carrier = carrier_bytes(
            record.kind(),
            &payload_hash(&payload),
            record.target_k(),
            date(example.date),
            "alice",
        )
        .expect("a carrier");
        assert_eq!(String::from_utf8_lossy(&carrier), example.carrier);
        assert_eq!(carrier_hash(&carrier), example.carrier_hash);
        let read_back = valid(example.payload.as_bytes());
        assert_eq!(encode(&read_back), payload);
        let facts = parse_carrier(&carrier).expect("a carrier");
        assert_eq!(
            facts,
            Carrier {
                kind: record.kind().as_str().to_owned(),
                payload_hash: example.payload_hash.to_owned(),
                target: record.target_k().to_owned(),
                date: date(example.date),
                user: "alice".to_owned(),
            }
        );
        assert_eq!(check_carrier_for(&read_back, &facts), Ok(()));
        assert_eq!(
            RecordKind::parse(record.kind().as_str()),
            Some(record.kind())
        );
    }
    let Record::ChangePoint(mut canonical) = point() else {
        panic!("a point");
    };
    canonical.members.reverse();
    assert_eq!(
        valid(CHANGE_POINT.payload.as_bytes()),
        Record::ChangePoint(canonical)
    );
    assert_eq!(valid(COMPARTMENT.payload.as_bytes()), compartment());
}

/// ENC-T05: the examples of the kinds and the role that this build lacks are unsupported, and
/// their carriers are still carriers.
#[test]
fn each_unbuilt_example_is_unsupported_and_its_carrier_parses() {
    for example in unbuilt() {
        assert!(
            matches!(
                read(example.payload.as_bytes()),
                ReadOutcome::Unsupported(_)
            ),
            "{}",
            example.payload
        );
        let facts = parse_carrier(example.carrier.as_bytes()).expect("a carrier");
        assert_eq!(facts.payload_hash, example.payload_hash);
        assert_eq!(facts.date, date(example.date));
        assert_eq!(
            payload_hash(example.payload.as_bytes()),
            example.payload_hash
        );
        assert_eq!(
            carrier_hash(example.carrier.as_bytes()),
            example.carrier_hash
        );
    }
    assert_outcome(
        CHANGE_LANDING.payload.as_bytes(),
        true,
        "record_kind change_landing is not built",
    );
    assert_outcome(
        &ISSUE_CHANGE_LINK_IMPLEMENTS
            .payload
            .replacen("\"implements\"", "\"reviews\"", 1)
            .into_bytes(),
        false,
        "role must be planned_for",
    );
    assert_eq!(RecordKind::parse("change_landing"), None);
}

/// ENC-T03 and ENC-T06: bytes that parse but are not canonical are invalid.
#[test]
fn bytes_that_are_not_canonical_are_invalid() {
    let p = COMPARTMENT.payload;
    let cases = [
        p.replacen("{\"anchor", "{ \"anchor", 1),
        format!("{p}\n"),
        p.replacen(
            r#""backend":"git","object_format":"sha1""#,
            r#""object_format":"sha1","backend":"git""#,
            1,
        ),
        p.replacen(
            r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#,
            r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291","0000000000000000000000000000000000000000"]"#,
            1,
        ),
        p.replacen(r#""role":"code""#, r#""role":"\u0063ode""#, 1),
        p.replacen(r#""role":"code""#, r#""r\u006fle":"code""#, 1),
    ];
    for case in cases {
        assert_ne!(case, p);
        assert_outcome(case.as_bytes(), false, "canonical");
    }
    let sorted = p.replacen(
        r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#,
        r#"["0000000000000000000000000000000000000000","fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#,
        1,
    );
    let Record::Compartment(declaration) = valid(sorted.as_bytes()) else {
        panic!("a compartment");
    };
    assert_eq!(declaration.anchor_commits.len(), 2);
}

/// Check ENC-T04, ENC-T05 and ENC-T15, in which each field and value fault gives its outcome.
#[test]
fn each_fault_of_a_payload_gives_its_outcome() {
    let cmp = COMPARTMENT.payload;
    let lca = LOGICAL_CHANGE_CHANGE_A.payload;
    let lcb = LOGICAL_CHANGE_CHANGE_B.payload;
    let pf = ISSUE_CHANGE_LINK_PLANNED_FOR.payload;
    let cvb = CHANGE_VERSION_BOUND.payload;
    let cva = CHANGE_VERSION_AFTER_AMEND.payload;
    let cp = CHANGE_POINT.payload;
    let a64 = "6ef9394655747d42a655ad912bbf5c4a965e648cb64eee382e9f9732773c14b4";
    let groups = |groups: &str, ids: &str| {
        lca.replacen(
            &format!(r#""alias_groups":[["{a64}"]]"#),
            &format!(r#""alias_groups":{groups}"#),
            1,
        )
        .replacen(
            &format!(r#""contributor_ids":["{a64}"]"#),
            &format!(r#""contributor_ids":{ids}"#),
            1,
        )
    };
    let git_source = format!(r#"{{"backend":"git","repository_id":"{REGISTRY}"}}"#);
    let cases: Vec<(String, bool, &str)> = vec![
        // Step 3: the version and the kind.
        ("[]".to_owned(), false, "payload is not an object"),
        (cmp.replacen(r#""schema_version":1"#, r#""schema_version":2"#, 1), true, "schema_version other than 1"),
        (cmp.replacen(r#""schema_version":1"#, r#""schema_version":"1""#, 1), false, "schema_version is missing"),
        (cmp.replacen(r#","schema_version":1"#, "", 1), false, "schema_version is missing"),
        (cmp.replacen(r#""record_kind":"compartment""#, r#""record_kind":3"#, 1), false, "record_kind is missing"),
        (cmp.replacen(r#""record_kind":"compartment""#, r#""record_kind":"widget""#, 1), true, "unknown record_kind"),
        // Step 4: the field set.
        (cmp.replacen(r#""role":"code","#, "", 1), false, "payload lacks the field role"),
        (cmp.replacen(r#""role":"code""#, r#""role":"code","zzz":"x""#, 1), false, "not allowed"),
        (cmp.replacen(r#""role":"code""#, r#""role":"code","role":"code""#, 1), false, "duplicate key"),
        // Steps 5 and 6: unknown values.
        (cmp.replacen(r#""backend":"git""#, r#""backend":"hg""#, 1), true, "unknown backend"),
        (cmp.replacen(r#""role":"code""#, r#""role":"docs""#, 1), true, "unknown role"),
        (lca.replacen(r#""backend":"git""#, r#""backend":"jj""#, 1), true, "unknown backend"),
        (lcb.replacen(r#""backend":"git""#, r#""backend":"jj""#, 1), true, "unknown backend"),
        (replace_nth(cvb, r#""backend":"git""#, r#""backend":"jj""#, 0), true, "unknown backend"),
        (replace_nth(cvb, r#""backend":"git""#, r#""backend":"jj""#, 1), true, "unknown backend"),
        (cp.replacen(r#""kind":"checkin""#, r#""kind":"blob""#, 1), true, "unknown member kind or store"),
        (cp.replacen(r#""store":"gest""#, r#""store":"s3""#, 1), true, "unknown member kind or store"),
        // Step 7: the compartment declaration.
        (cmp.replacen(r#""kind":"artifact""#, r#""kind":"task""#, 1), false, "registry.kind must be artifact"),
        (cmp.replacen(r#""role":"code""#, r#""role":"agentic""#, 1), false, "must have the role code"),
        (cmp.replacen(r#""object_format":"sha1""#, r#""object_format":"md5""#, 1), false, "object_format is not one of its values"),
        (cmp.replacen(r#""object_format":"sha1""#, r#""object_format":"sha256""#, 1), false, "an anchor commit is not lowercase hex"),
        (cmp.replacen(r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#, "[]", 1), false, "anchor_commits of a git compartment is empty"),
        (cmp.replacen(r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#, r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291","fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#, 1), false, "anchor_commits holds a duplicate"),
        (cmp.replacen(r#""backend":"git""#, r#""backend":5"#, 1), false, "backend is not one of its values"),
        // Step 7: identities, states and sources of a declaration.
        (lca.replacen(&format!(r#""key":"{A}""#), r#""key":7"#, 1), false, "change_id.key is not a string"),
        (lca.replacen(&format!(r#""key":"{A}""#), r#""key":"short""#, 1), false, "change_id.key is not 32 characters"),
        (replace_nth(lca, r#""kind":"artifact""#, r#""kind":"task""#, 0), false, "change_id.kind must be artifact"),
        (replace_nth(lca, r#""kind":"artifact""#, r#""kind":"task""#, 1), false, "entity_state.kind must be artifact"),
        (lca.replacen(HOST, &HOST.to_uppercase(), 1), false, "change_id.repository_id is not lowercase hex"),
        (lca.replacen("gest-ticket-v1", "gest-ticket-v2", 1), false, "projection_version must be gest-ticket-v1"),
        (lca.replacen("sha3-256-bytes-v1", "sha3-256-bytes-v2", 1), false, "comparison_algorithm must be"),
        (lca.replacen(r#""scope":"combined""#, r#""scope":"public""#, 1), false, "scope is not one of its values"),
        (replace_nth(lca, A_K, OTHER40, 1), false, "entity_state names another entity"),
        (replace_nth(lca, HOST, OTHER40, 1), false, "entity_state names another entity"),
        (replace_nth(lca, &format!(r#""key":"{A}""#), &format!(r#""key":"{B}""#), 1), false, "entity_state names another entity"),
        (replace_nth(lca, A_K, "zz", 1), false, "entity_state.ticket_uuid is not lowercase hex"),
        (replace_nth(lca, &format!(r#""key":"{A}""#), r#""key":"x""#, 1), false, "entity_state.key is not 32"),
        (replace_nth(lca, HOST, "x", 1), false, "entity_state.repository_id is not lowercase hex"),
        (lca.replacen(&format!(r#""ticket_uuid":"{A_K}""#), r#""ticket_uuid":"x""#, 1), false, "change_id.ticket_uuid is not lowercase hex"),
        (groups(&format!(r#"[["{a64}"]]"#), &format!(r#"["{a64}","{OTHER64}"]"#)), false, "differ from the union of the alias groups"),
        (groups(&format!(r#"[["{a64}"]]"#), "[]"), false, "differ from the union of the alias groups"),
        (groups(&format!(r#"[["{a64}"]]"#), r#"["6ef9"]"#), false, "contributor_ids is not lowercase hex"),
        (groups("[[]]", "[]"), false, "a group that is empty"),
        (groups(&format!(r#"[["{a64}","{OTHER64}"]]"#), &format!(r#"["{a64}","{OTHER64}"]"#)), false, "two names of one length"),
        (groups(&format!(r#"[["{OTHER40}","{HOST}"]]"#), &format!(r#"["{OTHER40}","{HOST}"]"#)), false, "two names of one length"),
        (groups(&format!(r#"[["{a64}"],["{OTHER40}","{a64}"]]"#), &format!(r#"["{a64}","{OTHER40}"]"#)), false, "alias_groups overlap"),
        (groups(&format!(r#"[["{a64}"],["{a64}"]]"#), &format!(r#"["{a64}"]"#)), false, "alias_groups holds a duplicate"),
        (groups(&format!(r#"["{a64}"]"#), &format!(r#"["{a64}"]"#)), false, "alias_groups is not an array"),
        (groups(&format!(r#"[["{a64}","{a64}"]]"#), &format!(r#"["{a64}"]"#)), false, "alias_groups holds a duplicate"),
        (lca.replacen(&format!(r#""repository_id":"{REGISTRY}""#), &format!(r#""repository_id":"{HOST}""#), 1), false, "source_repository.repository_id is not 32"),
        (lca.replacen(r#""backend":"git""#, r#""backend":"native""#, 1), false, "source_repository.repository_id is not lowercase hex"),
        (lca.replacen(&git_source, r#""git""#, 1), false, "source_repository is not an object"),
        (lca.replacen(&git_source, r#"{"backend":"git"}"#, 1), false, "source_repository lacks the field repository_id"),
        (lca.replacen(r#""planned_base":null"#, r#""planned_base":[]"#, 1), false, "planned_base is empty"),
        (lca.replacen(r#""planned_base":null"#, r#""planned_base":{}"#, 1), false, "planned_base is not an array"),
        (lca.replacen(r#""supersedes":[]"#, r#""supersedes":{}"#, 1), false, "supersedes is not an array"),
        // Step 7: commits.
        (lcb.replacen(r#""algorithm":"sha1""#, r#""algorithm":"sha3-256""#, 1), false, "planned_base.algorithm is not one of its values"),
        (lcb.replacen(r#""algorithm":"sha1""#, r#""algorithm":"sha256""#, 1), false, "planned_base.oid is not lowercase hex"),
        (cvb.replacen(r#""actual_parents":["#, r#""actual_parents":[1,"#, 1), false, "actual_parents is not an object"),
        (cvb.replacen(r#""external_change":null"#, r#""external_change":"x""#, 1), false, "external_change must be null"),
        (cvb.replacen(r#""resolution":null"#, r#""resolution":{"carrier":"1","payload":"2"}"#, 1), false, "resolution.carrier is not lowercase hex"),
        (cva.replacen(r#""carrier":"e95ad3"#, r#""carrier":"e95ad"#, 1), false, "supersedes.carrier is not lowercase hex"),
        (cva.replacen(r#"{"carrier":"e95ad3db1213a2aba75e5d3ff36950231a2cfc8b639c9f8027575e53976b2b5a","#, "{", 1), false, "supersedes lacks the field carrier"),
        (cva.replacen("]}", &format!(r#",{{"carrier":"{OTHER64}","payload":"fc14e69667c51191e20d8a2f27599af3580ac8bef80d570bd012d22708d12a3f"}}]}}"#), 1), false, "supersedes holds a duplicate"),
        // Step 7: the planned_for link.
        (pf.replacen(r#""role":"planned_for""#, r#""role":"blocks""#, 1), false, "role must be planned_for"),
        (pf.replacen(r#""versions":[]"#, &format!(r#""versions":[{{"carrier":"{OTHER64}","payload":"{OTHER64}"}}]"#), 1), false, "versions of a planned_for link must be empty"),
        (pf.replacen(r#""active":true"#, r#""active":"true""#, 1), false, "active is not a boolean"),
        (pf.replacen(r#""carrier":"65956e2b"#, r#""carrier":"X5956e2b"#, 1), false, "declaration.carrier is not lowercase hex"),
        (pf.replacen("knomyunqurvswprwxrlntykzkpwvkrto", "knomyunqurvswprwxrlntykzkpwvkrta", 1), false, "relation_id is not 32 characters"),
        (replace_nth(pf, &format!(r#""key":"{ISSUE}""#), &format!(r#""key":"{B}""#), 1), false, "issue_state names another entity"),
        (pf.replacen(r#""kind":"task""#, r#""kind":"artifact""#, 1), false, "issue.kind must be task"),
        // Step 7: the point and its members.
        (cp.replacen(r#""store":"native""#, r#""store":"gest""#, 1), false, "a checkin member needs a native compartment"),
        (cp.replacen(r#"{"compartment":null,"kind":"version""#, r#"{"compartment":{"id":"x","store":"gest"},"kind":"version""#, 1), false, "a version member needs a null compartment"),
        (cp.replacen(r#""store":"gest""#, r#""store":"native""#, 1), false, "a state member needs a gest compartment"),
        (cp.replacen(&format!(r#"{{"id":"{HOST}","store":"native"}}"#), r#""native""#, 1), false, "a member compartment is not an object"),
        (cp.replacen(r#""store":"native""#, r#""store":1"#, 1), false, "a member store is not a string"),
        (cp.replacen(&format!(r#""id":"{HOST}""#), r#""id":1"#, 1), false, "a member compartment ID is not a string"),
        (cp.replacen(r#""members":["#, r#""members":[1,"#, 1), false, "a member is not an object"),
        (cp.replacen(r#""kind":"checkin""#, r#""kind":1"#, 1), false, "a member kind is not a string"),
        (splice(cp, r#""members":"#, r#","record_kind""#, r#""members":{}"#), false, "members is not an array"),
        (splice(cp, r#""members":"#, r#","record_kind""#, r#""members":[]"#), false, "members is empty"),
        (cp.replacen(r#""active":true"#, r#""active":null"#, 1), false, "active is not a boolean"),
    ];
    for (case, unsupported, words) in cases {
        assert_outcome(case.as_bytes(), unsupported, words);
    }
}

/// Typed values that the encoder writes but the reader refuses.
#[test]
fn typed_values_with_a_bad_form_are_refused() {
    let point_with = |members: Vec<Member>| {
        Record::ChangePoint(ChangePoint {
            change_id: id(A, A_K),
            relation_id: "upxzzyuzrppvyoyuurktuuskpnytymyq".to_owned(),
            members,
            active: false,
            supersedes: vec![],
        })
    };
    let checkin = |compartment: &str, checkin: &str| Member::Checkin {
        compartment: compartment.to_owned(),
        checkin: checkin.to_owned(),
    };
    let mut bad_state = state(ISSUE, ISSUE_K, OTHER64);
    bad_state.contributor_ids.clear();
    let native = |role, object_format, anchors: Vec<String>| {
        Record::Compartment(CompartmentDeclaration {
            registry: id(REGISTRY, REGISTRY_K),
            backend: Backend::Native,
            role,
            object_format,
            anchor_commits: anchors,
        })
    };
    let cases: Vec<(Record, &str)> = vec![
        (
            point_with(vec![checkin("bad", OTHER40)]),
            "a native compartment ID",
        ),
        (
            point_with(vec![checkin(HOST, "abc")]),
            "a checkin member ref",
        ),
        (
            point_with(vec![checkin(HOST, OTHER40), checkin(HOST, OTHER40)]),
            "members holds a duplicate",
        ),
        (
            point_with(vec![
                Member::Version(reference(OTHER64, OTHER64)),
                Member::Version(reference(&"3".repeat(64), OTHER64)),
            ]),
            "members holds a duplicate",
        ),
        (
            point_with(vec![Member::Version(reference("1", "2"))]),
            "a version member ref.carrier",
        ),
        (
            point_with(vec![Member::State {
                project: "bad".to_owned(),
                state: state(ISSUE, ISSUE_K, OTHER64),
            }]),
            "a gest compartment ID is not a Gest key",
        ),
        (
            point_with(vec![Member::State {
                project: REGISTRY.to_owned(),
                state: bad_state,
            }]),
            "a state member ref.contributor_ids differ",
        ),
        (
            native(Role::Code, None, vec![]),
            "must have the role agentic",
        ),
        (
            native(Role::Agentic, Some(ObjectFormat::Sha1), vec![]),
            "object_format of a native compartment must be null",
        ),
        (
            native(Role::Agentic, None, vec![OTHER40.to_owned()]),
            "anchor_commits of a native compartment must be empty",
        ),
    ];
    for (record, words) in cases {
        let bytes = encode(&record);
        assert_outcome(&bytes, false, words);
        let diagnostic = encode_checked(&record).expect_err("a bad record");
        assert!(diagnostic.contains(words), "{diagnostic}");
    }
}

/// Every other form of each value that version 1 allows reads back to the same record.
#[test]
fn each_allowed_form_round_trips() {
    let mut shared = state(ISSUE, ISSUE_K, OTHER64);
    shared.scope = Scope::Shared;
    shared.contributor_ids = vec![OTHER64.to_owned(), OTHER40.to_owned()];
    shared.alias_groups = vec![vec![OTHER64.to_owned(), OTHER40.to_owned()]];
    let native_source = Source {
        backend: Backend::Native,
        repository_id: HOST.to_owned(),
    };
    let records = vec![
        Record::Compartment(CompartmentDeclaration {
            registry: id(REGISTRY, REGISTRY_K),
            backend: Backend::Native,
            role: Role::Agentic,
            object_format: None,
            anchor_commits: vec![],
        }),
        Record::Compartment(CompartmentDeclaration {
            registry: id(REGISTRY, REGISTRY_K),
            backend: Backend::Git,
            role: Role::Code,
            object_format: Some(ObjectFormat::Sha256),
            anchor_commits: vec![OTHER64.to_owned(), "0".repeat(64)],
        }),
        Record::LogicalChange(LogicalChange {
            change_id: id(A, A_K),
            entity_state: state(A, A_K, OTHER40),
            source_repository: None,
            planned_base: None,
            supersedes: vec![
                reference(OTHER64, OTHER64),
                reference(OTHER64, &"0".repeat(64)),
            ],
        }),
        Record::ChangeVersion(ChangeVersion {
            change_id: id(A, A_K),
            resolution: None,
            commit: CommitRef {
                algorithm: CommitAlgorithm::Sha3_256,
                oid: OTHER64.to_owned(),
                source_repository: native_source.clone(),
            },
            actual_parents: vec![
                CommitRef {
                    algorithm: CommitAlgorithm::Sha1,
                    oid: OTHER40.to_owned(),
                    source_repository: native_source,
                },
                CommitRef {
                    algorithm: CommitAlgorithm::Sha256,
                    oid: OTHER64.to_owned(),
                    source_repository: git(),
                },
            ],
            supersedes: vec![],
        }),
        Record::ChangePoint(ChangePoint {
            change_id: id(A, A_K),
            relation_id: "upxzzyuzrppvyoyuurktuuskpnytymyq".to_owned(),
            members: vec![
                Member::Checkin {
                    compartment: REGISTRY.to_owned(),
                    checkin: OTHER40.to_owned(),
                },
                Member::State {
                    project: REGISTRY.to_owned(),
                    state: shared,
                },
            ],
            active: false,
            supersedes: vec![],
        }),
    ];
    for record in records {
        let bytes = encode_checked(&record).expect("a valid record");
        let read_back = valid(&bytes);
        assert_eq!(encode(&read_back), bytes);
        assert_eq!(read_back.kind(), record.kind());
    }
}

/// ENC-T07: a payload over a limit is invalid before any parse result.
#[test]
fn a_payload_over_a_limit_is_invalid() {
    let p = COMPARTMENT.payload;
    let over = format!("{}{p}", " ".repeat(MAX_PAYLOAD + 1 - p.len()));
    assert_outcome(over.as_bytes(), false, "payload over 4194304 bytes");
    let full = format!("{}{p}", " ".repeat(MAX_PAYLOAD - p.len()));
    assert_outcome(full.as_bytes(), false, "canonical");
    let deep = p.replacen(
        r#""role":"code""#,
        r#""role":"code","x":[[[[[[[[1]]]]]]]]"#,
        1,
    );
    assert_outcome(deep.as_bytes(), false, "nesting over 8 levels");
    let elements = format!("[{}0]", "0,".repeat(65_536));
    let wide = p.replacen(
        r#"["fb2d98787303e00f3b21ea4ff07fe1e33fbc7291"]"#,
        &elements,
        1,
    );
    assert_outcome(wide.as_bytes(), false, "array over 65536 elements");
    assert_outcome(format!("\u{feff}{p}").as_bytes(), false, "byte order mark");
    assert_outcome(b"{\"a\":\"\xed\xa0\x80\"}", false, "invalid UTF-8");
    assert_outcome(br#"{"record_kind":"\udc00"}"#, false, "lone surrogate");
}

/// ENC-06: the reads of many records charge one cumulative allowance.
#[test]
fn reads_charge_one_cumulative_allowance() {
    let p = COMPARTMENT.payload.as_bytes();
    let mut allowance = Allowance::new(2 * p.len(), 1_000);
    assert!(matches!(
        read_with(p, &mut allowance),
        ReadOutcome::Valid(_)
    ));
    assert!(matches!(
        read_with(p, &mut allowance),
        ReadOutcome::Valid(_)
    ));
    assert_eq!(allowance.bytes(), 0);
    assert_eq!(
        read_with(p, &mut allowance),
        ReadOutcome::Invalid("work allowance of bytes exhausted".to_owned())
    );
    let mut allowance = Allowance::new(p.len(), 5);
    assert_eq!(
        read_with(p, &mut allowance),
        ReadOutcome::Invalid("work allowance of nodes exhausted".to_owned())
    );
    assert_eq!(
        Allowance::default(),
        Allowance::new(MAX_PAYLOAD, MAX_PAYLOAD)
    );
}

/// The carrier writer refuses arguments without their form.
#[test]
fn the_carrier_writer_refuses_bad_arguments() {
    let when = date("2026-11-22T12:00:01.5Z");
    let kind = RecordKind::ChangePoint;
    assert_eq!(
        carrier_bytes(kind, "abc", A_K, when, "alice"),
        Err(CarrierError(
            "payload hash is not 64 lowercase hex characters"
        ))
    );
    assert_eq!(
        carrier_bytes(kind, OTHER64, "abc", when, "alice"),
        Err(CarrierError("target K is not 40 lowercase hex characters"))
    );
    let empty = carrier_bytes(kind, OTHER64, A_K, when, "").expect_err("an empty user");
    assert_eq!(empty.to_string(), "user is empty");
    let carrier = carrier_bytes(kind, OTHER64, A_K, when, "a b\\c").expect("a carrier");
    let text = String::from_utf8(carrier.clone()).expect("UTF-8");
    assert!(
        text.contains("\nD 2026-11-22T12:00:01.500000000\nU a\\sb\\\\c\n"),
        "{text}"
    );
    let facts = parse_carrier(&carrier).expect("a carrier");
    assert_eq!(facts.user, "a b\\c");
    assert_eq!(facts.kind, "change_point");
}

/// ENC-T12: forged or malformed attachments are not carriers.
#[test]
fn forged_attachments_are_not_carriers() {
    let real = COMPARTMENT.carrier;
    let head = cards(real);
    let name = format!("gossil-compartment-{}.json", COMPARTMENT.payload_hash);
    let forged_source = head.replacen(
        &format!("{REGISTRY_K} {}", COMPARTMENT.payload_hash),
        &format!("{REGISTRY_K} {OTHER64}"),
        1,
    );
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (
            with_z(&forged_source),
            "A source differs from the hash in the name",
        ),
        (
            with_z(&head.replacen(&name, &format!("dir/{name}"), 1)),
            "A name is not",
        ),
        (
            with_z(&head.replacen("gossil-compartment-", "gossil--", 1)),
            "A name is not",
        ),
        (
            with_z(&head.replacen("gossil-compartment-", "gossil-Compartment-", 1)),
            "A name is not",
        ),
        (with_z(&head.replacen(".json", ".txt", 1)), "A name is not"),
        (
            with_z(&head.replacen("U alice\n", "U alice\nC comment\n", 1)),
            "cards are not exactly A, D, U and Z",
        ),
        (
            with_z(&head.replacen("D ", "N application/json\nD ", 1)),
            "cards are not exactly A, D, U and Z",
        ),
        (
            with_z(&head.replacen(
                "D 2026-11-22T12:00:01.000000000\nU alice\n",
                "U alice\nD 2026-11-22T12:00:01.000000000\n",
                1,
            )),
            "cards are not exactly A, D, U and Z",
        ),
        (
            with_z(&head.replacen(
                "D 2026-11-22T12:00:01.000000000",
                "D 2026-11-22T12:00:01",
                1,
            )),
            "D card is not UTC with nine fraction digits",
        ),
        (
            with_z(&head.replacen(
                "D 2026-11-22T12:00:01.000000000",
                "D 2026-11-22T12:00:01.00000000Z",
                1,
            )),
            "D card",
        ),
        (
            with_z(&head.replacen("D 2026-11-22T12:00:01.000000000", "D yesterday", 1)),
            "D card",
        ),
        (
            with_z(&head.replacen("U alice", "U ", 1)),
            "U card is empty or not a canonical token",
        ),
        (with_z(&head.replacen("U alice", "U al\\ice", 1)), "U card"),
        (
            with_z(&head.replacen(&format!(" {REGISTRY_K} "), " wiki ", 1)),
            "A target is not a K",
        ),
        (
            with_z(&head.replacen(&format!(" {REGISTRY_K} "), " ", 1)),
            "A card does not have a name, a target and a source",
        ),
        (
            real.replacen("Z 0", "Z 1", 1).into_bytes(),
            "Z card does not match",
        ),
        (real.trim_end().as_bytes().to_vec(), "no final newline"),
        (b"A \xff\n".to_vec(), "not UTF-8"),
    ];
    for (bytes, words) in cases {
        let NotCarrier(diagnostic) = parse_carrier(&bytes).expect_err("not a carrier");
        assert!(
            diagnostic.contains(words),
            "{diagnostic:?} lacks {words:?} for {}",
            String::from_utf8_lossy(&bytes)
        );
    }
    assert!(parse_carrier(real.as_bytes()).is_ok());
}

/// ENC-08: the kind in the name, the target and the payload must fit the record.
#[test]
fn a_carrier_must_fit_its_record() {
    let bound = version_bound();
    let facts = parse_carrier(CHANGE_VERSION_BOUND.carrier.as_bytes()).expect("a carrier");
    assert_eq!(check_carrier_for(&bound, &facts), Ok(()));
    let refused = |record: &Record, carrier: &Carrier, words: &str| {
        let NotCarrier(diagnostic) = check_carrier_for(record, carrier).expect_err("a misfit");
        assert!(diagnostic.contains(words), "{diagnostic}");
    };
    refused(
        &point(),
        &facts,
        "kind in the name differs from the record kind",
    );
    refused(&version_b(), &facts, "target is not the K of the record");
    refused(&version_amend(), &facts, "carrier names another payload");
    let declaration = parse_carrier(COMPARTMENT.carrier.as_bytes()).expect("a carrier");
    assert_eq!(check_carrier_for(&compartment(), &declaration), Ok(()));
    assert_eq!(compartment().target_k(), REGISTRY_K);
}

/// COMP-T29 and CHANGE-06: a done mark that replaces a record is invalid, and so is an
/// `implements` link with a declaration or with no version.
#[test]
fn a_done_mark_with_a_predecessor_and_a_bad_implements_link_are_invalid() {
    assert_eq!(done().into_done().map(|done| done.versions.len()), Some(1));
    assert_eq!(implements().into_done(), None);
    let finished = r#"{"carrier":"ff45fc75719c258aafec287de631b12a5e6d40cdd761aab43c319135766327c3","payload":"b953864fff40c1dda6efbb3fa379e8732d6621f585cd8bdd8ec978e80b72dfae"}"#;
    let successor = CHANGE_DONE.payload.replacen(
        r#""supersedes":[]"#,
        &format!(r#""supersedes":[{finished}]"#),
        1,
    );
    assert_outcome(successor.as_bytes(), false, "a done mark is final");
    let declared = ISSUE_CHANGE_LINK_IMPLEMENTS.payload.replacen(
        r#""declaration":null"#,
        &format!(r#""declaration":{finished}"#),
        1,
    );
    assert_outcome(declared.as_bytes(), false, "must be null");
    let empty = ISSUE_CHANGE_LINK_IMPLEMENTS.payload.replacen(
        &format!(r#""versions":[{finished}]"#),
        r#""versions":[]"#,
        1,
    );
    assert_outcome(
        empty.as_bytes(),
        false,
        "versions of an implements link is empty",
    );
    let empty_done = CHANGE_DONE.payload.replacen(
        &format!(r#""versions":[{finished}]"#),
        r#""versions":[]"#,
        1,
    );
    let Record::ChangeDone(done) = valid(empty_done.as_bytes()) else {
        panic!("a done mark");
    };
    assert!(done.versions.is_empty());
    assert_eq!(encode(&Record::ChangeDone(done)), empty_done.into_bytes());
}
