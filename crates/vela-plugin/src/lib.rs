//! Layered plugin framework for Vela:
//! - Layer 1: Built-in capability modules (`Routing`, `Capture`, `Diagnostics`).
//! - Layer 2: Traffic pipeline hooks (YAML Rule Packs), built-in protocol decoders
//!   (Protobuf / gRPC / HTTP+Protobuf), and external JSON-RPC plugins (`~/.vela/plugins`).

pub mod external;
pub mod matcher;
pub mod protobuf;
pub mod registry;
pub mod rules;
pub mod traits;

pub use external::{ExternalPluginHost, ExternalPluginManifest, SCAFFOLD_LANGS, scaffold_plugin};
pub use matcher::{
    CompiledMatcher, MatchTarget, TextPattern, json_path_matches, match_status_expr,
};
pub use protobuf::{
    ProtobufDecoderPlugin, decode_raw_protobuf_wire, unwrap_grpc_frame, wrap_grpc_frame,
};
pub use registry::PluginRegistry;
pub use rules::{YamlRulePackEngine, merge_json_patch};
pub use traits::{
    CapabilityPlugin, DecodeConfidence, DecodedPayload, MockResponse, PayloadDirection,
    PayloadMeta, ProtocolDecoderPlugin, RequestContext, ResponseContext, TrafficPipelineHook,
};
