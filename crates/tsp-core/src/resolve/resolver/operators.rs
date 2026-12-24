//! Operator protocol and index-read resolution.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn unary_expression_type(
        &mut self,
        operand: &Expression,
        operator: UnaryOperator,
    ) -> Option<usize> {
        match self.unary_operator_resolution(operand, operator) {
            OperatorTypeResolution::Known(type_id) => Some(type_id),
            OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
        }
    }

    pub(in crate::resolve) fn binary_expression_type(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
    ) -> Option<usize> {
        match self.binary_operator_resolution(left, right, operator) {
            OperatorTypeResolution::Known(type_id) => Some(type_id),
            OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
        }
    }

    pub(in crate::resolve) fn unary_operator_resolution(
        &mut self,
        operand: &Expression,
        operator: UnaryOperator,
    ) -> OperatorTypeResolution {
        let operand_type = self.static_type_for_expression(operand);
        let Some(operand_type) = operand_type else {
            return OperatorTypeResolution::Unknown;
        };
        if let Some(type_id) = self.primitive_unary_result(operand_type, operator) {
            return OperatorTypeResolution::Known(type_id);
        }
        let (protocol, method) = unary_operator_protocol(operator);
        self.protocol_operator_result(operand_type, None, protocol, method, false)
    }

    pub(in crate::resolve) fn primitive_unary_result(
        &mut self,
        operand: usize,
        operator: UnaryOperator,
    ) -> Option<usize> {
        let original = operand;
        let operand = self.widened_primitive_type(operand)?;
        match (operator, operand) {
            (UnaryOperator::Not, StaticType::Boolean) => {
                Some(self.intern_type(StaticType::Boolean))
            }
            (
                UnaryOperator::Positive | UnaryOperator::Negate | UnaryOperator::BitwiseNot,
                StaticType::Int,
            ) => Some(self.intern_type(StaticType::Int)),
            (UnaryOperator::Positive | UnaryOperator::Negate, StaticType::Float) => {
                Some(self.intern_type(StaticType::Float))
            }
            _ => None,
        }
        .or_else(|| {
            let kind = self.numeric_kind(original)?;
            match (kind, operator) {
                (NumericKind::FixedInt, UnaryOperator::Positive)
                | (NumericKind::FixedInt, UnaryOperator::Negate)
                | (NumericKind::FixedInt, UnaryOperator::BitwiseNot)
                | (NumericKind::FixedFloat, UnaryOperator::Positive)
                | (NumericKind::FixedFloat, UnaryOperator::Negate) => Some(original),
                _ => None,
            }
        })
    }

    pub(in crate::resolve) fn numeric_kind(&self, type_id: usize) -> Option<NumericKind> {
        match self.types.get(type_id)? {
            StaticType::Int | StaticType::Literal(StaticLiteral::Int(_)) => Some(NumericKind::Int),
            StaticType::Float | StaticType::Literal(StaticLiteral::Float(_)) => {
                Some(NumericKind::Float)
            }
            StaticType::Class(name) | StaticType::GenericClass { name, .. } => {
                fixed_width_numeric_kind(name)
            }
            StaticType::This(Some(bound)) => self.numeric_kind(*bound),
            _ => None,
        }
    }

    pub(in crate::resolve) fn widened_primitive_type(&self, type_id: usize) -> Option<StaticType> {
        match self.types.get(type_id)? {
            StaticType::This(Some(bound)) => self.widened_primitive_type(*bound),
            StaticType::Literal(literal) => Some(literal.primitive()),
            StaticType::Union(members) => {
                let mut primitive = None;
                for member in members {
                    let widened = self.widened_primitive_type(*member)?;
                    if !matches!(
                        widened,
                        StaticType::Boolean
                            | StaticType::Int
                            | StaticType::String
                            | StaticType::Float
                            | StaticType::Symbol
                    ) {
                        return None;
                    }
                    if primitive.as_ref().is_some_and(|existing| {
                        self.static_type_key(existing) != self.static_type_key(&widened)
                    }) {
                        return None;
                    }
                    primitive = Some(widened);
                }
                primitive
            }
            static_type => Some(static_type.clone()),
        }
    }

    pub(in crate::resolve) fn widen_literal_type(&mut self, type_id: usize) -> usize {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Literal(literal)) => self.intern_type(literal.primitive()),
            Some(StaticType::EnumMember { enum_name, .. }) => {
                self.intern_type(StaticType::Enum(enum_name))
            }
            Some(StaticType::Union(members)) => {
                let members = members
                    .into_iter()
                    .map(|member| self.widen_literal_type(member))
                    .collect::<Vec<_>>();
                self.intern_union(members)
            }
            _ => type_id,
        }
    }

    pub(in crate::resolve) fn binary_operator_resolution(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
    ) -> OperatorTypeResolution {
        if operator == BinaryOperator::NullishCoalescing {
            let left_type = self.static_type_for_expression(left);
            let right_type = self.static_type_for_expression(right);
            return match (left_type, right_type) {
                (Some(left_type), Some(right_type)) => {
                    let Some(left_type) = self.non_nullish_type(left_type) else {
                        return OperatorTypeResolution::Unknown;
                    };
                    OperatorTypeResolution::Known(self.intern_union([left_type, right_type]))
                }
                (None, Some(right_type)) => OperatorTypeResolution::Known(right_type),
                (Some(left_type), None) => OperatorTypeResolution::Known(left_type),
                (None, None) => OperatorTypeResolution::Unknown,
            };
        }

        let left_type = self.static_type_for_expression(left);
        let right_type = self.static_type_for_expression(right);
        let (Some(left_type), Some(right_type)) = (left_type, right_type) else {
            return OperatorTypeResolution::Unknown;
        };

        if self.numeric_kind(left_type).is_some() && self.numeric_kind(right_type).is_some() {
            return self
                .primitive_binary_result(left_type, right_type, operator)
                .map_or(
                    OperatorTypeResolution::Unsupported,
                    OperatorTypeResolution::Known,
                );
        }

        if matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
        ) {
            if self.protocol_method_available(left_type, "Equatable", "equals") {
                return self.protocol_operator_result(
                    left_type,
                    Some(right),
                    "Equatable",
                    "equals",
                    true,
                );
            }
            return OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean));
        }

        if let Some(type_id) = self.primitive_binary_result(left_type, right_type, operator) {
            return OperatorTypeResolution::Known(type_id);
        }

        let Some((protocol, method)) = binary_operator_protocol(operator) else {
            return OperatorTypeResolution::Unsupported;
        };
        let boolean_result = matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
                | BinaryOperator::Less
                | BinaryOperator::LessEqual
                | BinaryOperator::Greater
                | BinaryOperator::GreaterEqual
                | BinaryOperator::LogicalAnd
                | BinaryOperator::LogicalOr
        );
        let protocol_available = self.protocol_method_available(left_type, protocol, method);
        let result =
            self.protocol_operator_result(left_type, Some(right), protocol, method, boolean_result);
        if matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
        ) && result == OperatorTypeResolution::Unsupported
            && !protocol_available
        {
            return OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean));
        }
        result
    }

    pub(in crate::resolve) fn primitive_binary_result(
        &mut self,
        left: usize,
        right: usize,
        operator: BinaryOperator,
    ) -> Option<usize> {
        if matches!(
            operator,
            BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr
        ) {
            let left_never = matches!(self.types.get(left), Some(StaticType::Never));
            let right_never = matches!(self.types.get(right), Some(StaticType::Never));
            if left_never || right_never {
                let other = if left_never { right } else { left };
                if (left_never && right_never)
                    || matches!(
                        self.widened_primitive_type(other),
                        Some(StaticType::Boolean)
                    )
                {
                    return Some(self.intern_type(StaticType::Boolean));
                }
            }
        }
        if let (Some(left_kind), Some(right_kind)) =
            (self.numeric_kind(left), self.numeric_kind(right))
        {
            let same_numeric_type = match (left_kind, right_kind) {
                (NumericKind::Int, NumericKind::Int) | (NumericKind::Float, NumericKind::Float) => {
                    true
                }
                (NumericKind::FixedInt, NumericKind::FixedInt)
                | (NumericKind::FixedFloat, NumericKind::FixedFloat) => left == right,
                _ => false,
            };
            let comparison = matches!(
                operator,
                BinaryOperator::Equal
                    | BinaryOperator::StrictEqual
                    | BinaryOperator::NotEqual
                    | BinaryOperator::Less
                    | BinaryOperator::LessEqual
                    | BinaryOperator::Greater
                    | BinaryOperator::GreaterEqual
            );
            let bitwise = matches!(
                operator,
                BinaryOperator::BitwiseAnd
                    | BinaryOperator::BitwiseOr
                    | BinaryOperator::BitwiseXor
                    | BinaryOperator::ShiftLeft
                    | BinaryOperator::ShiftRight
                    | BinaryOperator::UnsignedShiftRight
            );
            if !same_numeric_type
                || (bitwise && matches!(left_kind, NumericKind::Float | NumericKind::FixedFloat))
            {
                return None;
            }
            if comparison {
                return Some(self.intern_type(StaticType::Boolean));
            }
            return Some(match left_kind {
                NumericKind::Int => self.intern_type(StaticType::Int),
                NumericKind::Float => self.intern_type(StaticType::Float),
                NumericKind::FixedInt | NumericKind::FixedFloat => left,
            });
        }
        let left = self.widened_primitive_type(left)?;
        let right = self.widened_primitive_type(right)?;
        let same = |primitive: StaticType| {
            std::mem::discriminant(&left) == std::mem::discriminant(&primitive)
                && std::mem::discriminant(&right) == std::mem::discriminant(&primitive)
        };
        match operator {
            BinaryOperator::Equal
            | BinaryOperator::StrictEqual
            | BinaryOperator::NotEqual
            | BinaryOperator::StrictNotEqual => None,
            BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr => {
                if matches!(&left, StaticType::Boolean) && matches!(&right, StaticType::Boolean) {
                    Some(self.intern_type(StaticType::Boolean))
                } else {
                    None
                }
            }
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                if same(StaticType::Int) || same(StaticType::String) || same(StaticType::Float) {
                    Some(self.intern_type(StaticType::Boolean))
                } else {
                    None
                }
            }
            BinaryOperator::Add => {
                if same(StaticType::Int) {
                    Some(self.intern_type(StaticType::Int))
                } else if same(StaticType::String) {
                    Some(self.intern_type(StaticType::String))
                } else if same(StaticType::Float) {
                    Some(self.intern_type(StaticType::Float))
                } else {
                    None
                }
            }
            BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Remainder
            | BinaryOperator::Exponent => {
                if same(StaticType::Int) {
                    Some(self.intern_type(StaticType::Int))
                } else if same(StaticType::Float) {
                    Some(self.intern_type(StaticType::Float))
                } else {
                    None
                }
            }
            BinaryOperator::BitwiseAnd
            | BinaryOperator::BitwiseOr
            | BinaryOperator::BitwiseXor
            | BinaryOperator::ShiftLeft
            | BinaryOperator::ShiftRight
            | BinaryOperator::UnsignedShiftRight => {
                if same(StaticType::Int) {
                    Some(self.intern_type(StaticType::Int))
                } else {
                    None
                }
            }
            BinaryOperator::NullishCoalescing => None,
        }
    }

    pub(in crate::resolve) fn protocol_operator_result(
        &mut self,
        receiver: usize,
        operand: Option<&Expression>,
        protocol: &str,
        method: &str,
        boolean_result: bool,
    ) -> OperatorTypeResolution {
        if self
            .protocol_method_contracts(receiver, protocol, method)
            .is_none()
        {
            return self.static_protocol_operator_result(
                receiver,
                operand,
                protocol,
                method,
                boolean_result,
            );
        }
        let arguments = operand
            .map(|operand| vec![CallArgument::Expression(operand.clone())])
            .unwrap_or_default();
        let Some(return_type) = self.operator_method_call_return(receiver, method, &arguments)
        else {
            return OperatorTypeResolution::Unsupported;
        };
        if boolean_result || protocol == "LogicalNot" {
            let Some(signature) =
                self.std_protocol_signature_from_arguments(protocol, method, &[], receiver)
            else {
                return OperatorTypeResolution::Unsupported;
            };
            if !self.static_types_compatible(signature.return_type, return_type) {
                return OperatorTypeResolution::Unsupported;
            }
        }
        if boolean_result {
            OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean))
        } else {
            OperatorTypeResolution::Known(return_type)
        }
    }

    pub(in crate::resolve) fn operator_method_call_return(
        &mut self,
        receiver: usize,
        method: &str,
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let receiver = self.receiver_from_static_type(receiver)?;
        let method_type = self.receiver_method_static_type(&receiver, method)?;
        self.callable_static_type_call_return(method_type, &[], arguments, None, None)
    }

    pub(in crate::resolve) fn protocol_method_contracts(
        &self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> Option<Vec<CallableContract>> {
        let (receiver_name, is_interface) = match self.types.get(receiver)? {
            StaticType::Class(name) | StaticType::GenericClass { name, .. } => {
                (name.as_str(), false)
            }
            StaticType::Interface(name) | StaticType::GenericInterface { name, .. } => {
                (name.as_str(), true)
            }
            _ => return None,
        };
        if is_interface {
            if !self.interface_implements_std_protocol(receiver_name, protocol) {
                return None;
            }
        } else if !self.class_implements_std_interface(receiver_name, protocol) {
            return None;
        }

        if !is_interface {
            let contracts =
                self.method_contracts(receiver_name, method, false, &mut HashSet::new())?;
            if !contracts.is_empty() {
                return Some(contracts);
            }
            return None;
        }

        self.interfaces
            .get(receiver_name)
            .filter(|_| std_operator_protocol(receiver_name).is_none())
            .and_then(|info| info.methods.get(method))
            .filter(|contracts| !contracts.is_empty())
            .cloned()
    }

    pub(in crate::resolve) fn protocol_method_available(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> bool {
        self.std_protocol_signature(receiver, protocol, method)
            .is_some()
            || self
                .protocol_method_contracts(receiver, protocol, method)
                .is_some()
    }

    pub(in crate::resolve) fn std_protocol_type_arguments_for_receiver(
        &mut self,
        receiver: usize,
        protocol: &str,
    ) -> Option<Vec<usize>> {
        match self.types.get(receiver).cloned()? {
            StaticType::Interface(name) => self.std_protocol_type_arguments_for_named(
                &name,
                &[],
                protocol,
                &mut HashSet::new(),
            ),
            StaticType::GenericInterface { name, arguments } => self
                .std_protocol_type_arguments_for_named(
                    &name,
                    &arguments,
                    protocol,
                    &mut HashSet::new(),
                ),
            StaticType::Class(name) => self.std_protocol_type_arguments_for_named(
                &name,
                &[],
                protocol,
                &mut HashSet::new(),
            ),
            StaticType::GenericClass { name, arguments } => self
                .std_protocol_type_arguments_for_named(
                    &name,
                    &arguments,
                    protocol,
                    &mut HashSet::new(),
                ),
            _ => None,
        }
    }

    pub(in crate::resolve) fn std_protocol_type_arguments_for_named(
        &mut self,
        name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        if std_operator_protocol(name) == Some(protocol) {
            return Some(arguments.to_vec());
        }
        if self.interfaces.contains_key(name) {
            return self.interface_std_protocol_type_arguments(name, arguments, protocol, visited);
        }
        if self.classes.contains_key(name) {
            return self.class_std_protocol_type_arguments(name, arguments, protocol, visited);
        }
        None
    }

    pub(in crate::resolve) fn interface_std_protocol_type_arguments(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let visit_key = format!("interface:{interface_name}<{arguments:?}>:{protocol}");
        if !visited.insert(visit_key) {
            return None;
        }
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        for base in &contract.base_types {
            if let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            {
                if let Some((base_name, base_arguments)) = self.interface_type_parts(base_id) {
                    if let Some(arguments) = self.std_protocol_type_arguments_for_named(
                        &base_name,
                        &base_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
            }
        }
        None
    }

    pub(in crate::resolve) fn class_std_protocol_type_arguments(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let visit_key = format!("class:{class_name}<{arguments:?}>:{protocol}");
        if !visited.insert(visit_key) {
            return None;
        }
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        for implemented in &info.implemented_interface_types {
            if let Some(implemented_id) = self.static_type_for_annotation_inner(
                implemented,
                &substitutions,
                &mut HashSet::new(),
            ) {
                if let Some((implemented_name, implemented_arguments)) =
                    self.interface_type_parts(implemented_id)
                {
                    if let Some(arguments) = self.std_protocol_type_arguments_for_named(
                        &implemented_name,
                        &implemented_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
            }
        }
        for base in &info.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            match self.types.get(base_id).cloned() {
                Some(StaticType::Class(base_name)) => {
                    if let Some(arguments) =
                        self.class_std_protocol_type_arguments(&base_name, &[], protocol, visited)
                    {
                        return Some(arguments);
                    }
                }
                Some(StaticType::GenericClass {
                    name,
                    arguments: base_arguments,
                }) => {
                    if let Some(arguments) = self.class_std_protocol_type_arguments(
                        &name,
                        &base_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
                _ => {}
            }
        }
        None
    }

    pub(in crate::resolve) fn std_protocol_signature_from_arguments(
        &mut self,
        protocol: &str,
        method: &str,
        arguments: &[usize],
        receiver: usize,
    ) -> Option<StaticProtocolSignature> {
        let expected_method = match protocol {
            "Addition" => "add",
            "Subtraction" => "subtract",
            "Multiplication" => "multiply",
            "Division" => "divide",
            "Remainder" => "remainder",
            "Exponentiation" => "exponentiate",
            "BitwiseAnd" => "bitwiseAnd",
            "BitwiseOr" => "bitwiseOr",
            "BitwiseXor" => "bitwiseXor",
            "LeftShift" => "leftShift",
            "RightShift" => "rightShift",
            "UnsignedRightShift" => "unsignedRightShift",
            "Positive" => "positive",
            "Negation" => "negate",
            "LogicalNot" => "not",
            "BitwiseNot" => "bitwiseNot",
            "Equatable" => "equals",
            "Comparable" => "compareTo",
            "IndexReadable" => "get",
            "IndexWritable" => "set",
            _ => return None,
        };
        if method != expected_method {
            return None;
        }

        let operand = |index: usize, default: Option<usize>| {
            arguments.get(index).copied().or(default).or(Some(receiver))
        };
        let boolean = self.intern_type(StaticType::Boolean);
        let void = self.intern_type(StaticType::Void);
        let ordering =
            self.intern_type(StaticType::Enum("<std:std/operator>::Ordering".to_owned()));
        let number = self.intern_type(StaticType::Int);
        match protocol {
            "Addition" | "Subtraction" | "Multiplication" | "Division" | "Remainder"
            | "Exponentiation" | "BitwiseAnd" | "BitwiseOr" | "BitwiseXor" => {
                Some(StaticProtocolSignature {
                    parameters: vec![operand(0, Some(receiver))?],
                    return_type: operand(1, Some(receiver))?,
                })
            }
            "LeftShift" | "RightShift" | "UnsignedRightShift" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(number))?],
                return_type: operand(1, Some(receiver))?,
            }),
            "Positive" | "Negation" | "BitwiseNot" => Some(StaticProtocolSignature {
                parameters: Vec::new(),
                return_type: operand(0, Some(receiver))?,
            }),
            "LogicalNot" => Some(StaticProtocolSignature {
                parameters: Vec::new(),
                return_type: boolean,
            }),
            "Equatable" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(receiver))?],
                return_type: boolean,
            }),
            "Comparable" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(receiver))?],
                return_type: ordering,
            }),
            "IndexReadable" => Some(StaticProtocolSignature {
                parameters: vec![arguments.first().copied()?],
                return_type: arguments.get(1).copied()?,
            }),
            "IndexWritable" => Some(StaticProtocolSignature {
                parameters: vec![arguments.first().copied()?, arguments.get(1).copied()?],
                return_type: void,
            }),
            _ => None,
        }
    }

    pub(in crate::resolve) fn std_protocol_signature(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> Option<StaticProtocolSignature> {
        let arguments = self.std_protocol_type_arguments_for_receiver(receiver, protocol)?;
        self.std_protocol_signature_from_arguments(protocol, method, &arguments, receiver)
    }

    pub(in crate::resolve) fn static_protocol_operator_result(
        &mut self,
        receiver: usize,
        operand: Option<&Expression>,
        protocol: &str,
        method: &str,
        boolean_result: bool,
    ) -> OperatorTypeResolution {
        let Some(signature) = self.std_protocol_signature(receiver, protocol, method) else {
            return OperatorTypeResolution::Unsupported;
        };
        if let Some(operand) = operand {
            let Some(actual) = self.static_type_for_expression(operand) else {
                return OperatorTypeResolution::Unknown;
            };
            let Some(expected) = signature.parameters.first().copied() else {
                return OperatorTypeResolution::Unsupported;
            };
            if !self.static_types_compatible(expected, actual) {
                return OperatorTypeResolution::Unsupported;
            }
        }
        if boolean_result {
            OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean))
        } else {
            OperatorTypeResolution::Known(signature.return_type)
        }
    }

    pub(in crate::resolve) fn protocol_receiver_substitutions(
        &self,
        receiver: usize,
    ) -> HashMap<String, usize> {
        match self.types.get(receiver) {
            Some(StaticType::GenericClass { name, arguments }) => {
                self.class_type_substitutions(name, arguments)
            }
            Some(StaticType::GenericInterface { name, arguments }) => self
                .interfaces
                .get(name)
                .map(|contract| {
                    contract
                        .type_parameters
                        .iter()
                        .zip(arguments)
                        .map(|(parameter, argument)| (parameter.name.name.clone(), *argument))
                        .collect()
                })
                .unwrap_or_default(),
            _ => HashMap::new(),
        }
    }

    pub(in crate::resolve) fn check_unary_operator(
        &mut self,
        operand: &Expression,
        operator: UnaryOperator,
        span: Span,
    ) {
        if operator == UnaryOperator::Not && self.std_value_name(operand) == Some("LogicalNot") {
            if self.reported_operator_errors.insert((span.start, span.end)) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "operator-protocol",
                    "`LogicalNot.not()` is a static protocol operation and cannot be used as a unary `!` operator",
                ));
            }
            return;
        }
        if self.unary_operator_resolution(operand, operator) != OperatorTypeResolution::Unsupported
        {
            return;
        }
        let (protocol, method) = unary_operator_protocol(operator);
        self.report_operator_protocol(span, protocol, method);
    }

    pub(in crate::resolve) fn check_binary_operator(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
        span: Span,
    ) {
        if self.binary_operator_resolution(left, right, operator)
            != OperatorTypeResolution::Unsupported
        {
            return;
        }
        let Some((protocol, method)) = binary_operator_protocol(operator) else {
            if self.reported_operator_errors.insert((span.start, span.end)) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "logical-operand-type",
                    "logical operators require both operands to have type `Boolean`",
                ));
            }
            return;
        };
        self.report_operator_protocol(span, protocol, method);
    }

    pub(in crate::resolve) fn report_operator_protocol(
        &mut self,
        span: Span,
        protocol: &str,
        method: &str,
    ) {
        if !self.reported_operator_errors.insert((span.start, span.end)) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "operator-protocol",
            format!(
                "operator requires the receiver to implement `{protocol}.{method}` with a compatible operand"
            ),
        ));
    }

    pub(in crate::resolve) fn module_expression_string(&self, expr: &Expression) -> Option<&str> {
        self.module_strings
            .as_ref()
            .and_then(|s| s.get(expr))
            .or_else(|| self.linked_imports.as_ref()?.expression_string(expr))
    }

    pub(in crate::resolve) fn module_namespace_receiver(
        &mut self,
        object: &Expression,
    ) -> Option<Rc<LinkedModule>> {
        let ty = self.present_chain_operand_type(object)?;
        self.module_namespace_types.get(&ty).cloned()
    }

    pub(in crate::resolve) fn module_index_type(
        &mut self,
        module: &LinkedModule,
        index: &Expression,
        diagnose: bool,
    ) -> Option<usize> {
        let key = if let Some(name) = self.module_expression_string(index).map(str::to_owned) {
            self.intern_type(StaticType::Literal(StaticLiteral::String(name)))
        } else {
            self.static_type_for_expression(index)?
        };
        let keys = match self.types.get(key)? {
            StaticType::Union(keys) => keys.clone(),
            _ => vec![key],
        };
        let mut types = Vec::new();
        for key in keys {
            let Some(StaticType::Literal(StaticLiteral::String(name))) =
                self.types.get(key).cloned()
            else {
                if diagnose {
                    self.report_indexed_access_error(
                        index.span,
                        "invalid-index-type",
                        "module namespace reads require a statically known exported name",
                    );
                }
                return None;
            };
            let path = [name];
            match Self::linked_export_at_path(module, &path) {
                Some(LinkedExport {
                    value: Some(LinkedValue::Macro(_)),
                    ..
                }) => {
                    if diagnose {
                        self.report_macro_as_value(index.span, &path[0]);
                    }
                    return None;
                }
                Some(export) if export.value.is_some() || export.namespace.is_some() => {
                    types.push(self.module_value_path_static_type(module, &path)?);
                }
                _ => {
                    if diagnose {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            index.span,
                            "namespace-member-missing",
                            format!(
                                "module `{}` has no exported value member `{}`",
                                module.path.display(),
                                path[0]
                            ),
                        ));
                    }
                    return None;
                }
            }
        }
        Some(self.intern_union(types))
    }

    pub(in crate::resolve) fn index_read_resolution(
        &mut self,
        object_type: usize,
        index: &Expression,
    ) -> OperatorTypeResolution {
        if let Some(module) = self.module_namespace_types.get(&object_type).cloned() {
            return self.module_index_type(&module, index, false).map_or(
                OperatorTypeResolution::Unknown,
                OperatorTypeResolution::Known,
            );
        }
        let object_type = self.types.get(object_type).cloned();
        let Some(object_type) = object_type else {
            return OperatorTypeResolution::Unknown;
        };
        let key_type = self.static_type_for_expression(index);
        match object_type {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                self.tuple_index_type(&elements, index).map_or(
                    OperatorTypeResolution::Unknown,
                    OperatorTypeResolution::Known,
                )
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                OperatorTypeResolution::Known(element)
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => {
                OperatorTypeResolution::Known(self.intern_type(StaticType::String))
            }
            StaticType::Unknown | StaticType::Never => OperatorTypeResolution::Unknown,
            StaticType::Class(name) => self.index_read_named(
                &name,
                &[],
                false,
                index,
                key_type,
                StaticType::Class(name.clone()),
            ),
            StaticType::GenericClass { name, arguments } => self.index_read_named(
                &name,
                &arguments,
                false,
                index,
                key_type,
                StaticType::GenericClass {
                    name: name.clone(),
                    arguments: arguments.clone(),
                },
            ),
            StaticType::Interface(name) => self.index_read_named(
                &name,
                &[],
                true,
                index,
                key_type,
                StaticType::Interface(name.clone()),
            ),
            StaticType::GenericInterface { name, arguments } => self.index_read_named(
                &name,
                &arguments,
                true,
                index,
                key_type,
                StaticType::GenericInterface {
                    name: name.clone(),
                    arguments: arguments.clone(),
                },
            ),
            StaticType::Structural(object_index) => {
                if let Some(key_type) = key_type {
                    if let Some(StaticType::Literal(StaticLiteral::String(name))) =
                        self.types.get(key_type).cloned()
                    {
                        if let Some(property) = self.structural_property(object_index, &name) {
                            let mut type_id = property.type_id;
                            if property.optional {
                                let undefined = self.intern_type(StaticType::Undefined);
                                type_id = self.intern_union([type_id, undefined]);
                            }
                            return OperatorTypeResolution::Known(type_id);
                        }
                    }
                    if let Some(signature) = self.structural_index_signature(object_index, key_type)
                    {
                        return OperatorTypeResolution::Known(signature.value_type);
                    }
                }
                OperatorTypeResolution::Unknown
            }
            _ => {
                let object_type = self.intern_type(object_type);
                self.protocol_operator_result(
                    object_type,
                    Some(index),
                    "IndexReadable",
                    "get",
                    false,
                )
            }
        }
    }

    pub(in crate::resolve) fn index_read_named(
        &mut self,
        name: &str,
        arguments: &[usize],
        is_interface: bool,
        index: &Expression,
        key_type: Option<usize>,
        receiver: StaticType,
    ) -> OperatorTypeResolution {
        if let Some(key_type) = key_type {
            if let Some((value_type, _)) = self.named_index_signature_type(
                name,
                arguments,
                key_type,
                is_interface,
                &mut HashSet::new(),
            ) {
                return OperatorTypeResolution::Known(value_type);
            }
        }
        let receiver = self.intern_type(receiver);
        self.protocol_operator_result(receiver, Some(index), "IndexReadable", "get", false)
    }

    pub(in crate::resolve) fn check_index_read(
        &mut self,
        object: &Expression,
        index: &Expression,
        span: Span,
    ) {
        let Some(object_type) = self.present_chain_operand_type(object) else {
            return;
        };
        if let Some(module) = self.module_namespace_types.get(&object_type).cloned() {
            self.module_index_type(&module, index, true);
            return;
        }
        match self.index_read_resolution(object_type, index) {
            OperatorTypeResolution::Unsupported => {
                self.report_operator_protocol(span, "IndexReadable", "get");
            }
            OperatorTypeResolution::Known(_) | OperatorTypeResolution::Unknown => {}
        }
    }

    pub(in crate::resolve) fn uses_index_operator(
        &mut self,
        object: &Expression,
        index: &Expression,
    ) -> bool {
        let ExpressionKind::StringLiteral(property) = &index.kind else {
            return true;
        };
        let Some(receiver_type) = self.present_chain_operand_type(object) else {
            return false;
        };
        if !self.protocol_method_available(receiver_type, "IndexReadable", "get")
            && !self.protocol_method_available(receiver_type, "IndexWritable", "set")
        {
            return false;
        }
        self.receiver_from_static_type(receiver_type)
            .is_some_and(|receiver| {
                self.receiver_member_views(&receiver, &property.value)
                    .is_empty()
            })
    }

    pub(in crate::resolve) fn index_storage_type(
        &mut self,
        object_type: usize,
        index: &Expression,
    ) -> Option<usize> {
        match self.types.get(object_type).cloned()? {
            StaticType::Tuple(elements) => self.tuple_index_storage_type(&elements, index),
            StaticType::ReadonlyTuple(_) => None,
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => Some(element),
            StaticType::Unknown | StaticType::Never | StaticType::String => None,
            StaticType::Class(name) => self.named_index_storage_type(&name, &[], false, index),
            StaticType::GenericClass { name, arguments } => {
                self.named_index_storage_type(&name, &arguments, false, index)
            }
            StaticType::Interface(name) => self.named_index_storage_type(&name, &[], true, index),
            StaticType::GenericInterface { name, arguments } => {
                self.named_index_storage_type(&name, &arguments, true, index)
            }
            StaticType::Structural(object_index) => {
                let key_type = self.static_type_for_expression(index)?;
                if let Some(StaticType::Literal(StaticLiteral::String(name))) =
                    self.types.get(key_type).cloned()
                {
                    if let Some(property) = self.structural_property(object_index, &name) {
                        return (!property.readonly).then_some(property.type_id);
                    }
                }
                let signature = self.structural_index_signature(object_index, key_type)?;
                (!signature.readonly).then_some(signature.value_type)
            }
            _ => self.protocol_method_parameter_type(object_type, "IndexWritable", "set", 1),
        }
    }

    pub(in crate::resolve) fn named_index_storage_type(
        &mut self,
        name: &str,
        arguments: &[usize],
        is_interface: bool,
        index: &Expression,
    ) -> Option<usize> {
        let key_type = self.static_type_for_expression(index)?;
        let (value_type, readonly) = self.named_index_signature_type(
            name,
            arguments,
            key_type,
            is_interface,
            &mut HashSet::new(),
        )?;
        (!readonly).then_some(value_type)
    }

    pub(in crate::resolve) fn protocol_method_parameter_type(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
        parameter_index: usize,
    ) -> Option<usize> {
        if let Some(signature) = self.std_protocol_signature(receiver, protocol, method) {
            return signature.parameters.get(parameter_index).copied();
        }
        let contracts = self.protocol_method_contracts(receiver, protocol, method)?;
        let substitutions = self.protocol_receiver_substitutions(receiver);
        let mut candidates = Vec::new();
        for contract in contracts {
            let Some(type_node) = contract
                .parameters
                .get(parameter_index)
                .and_then(|parameter| parameter.type_node.as_ref())
            else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation_inner(
                type_node,
                &substitutions,
                &mut HashSet::new(),
            ) {
                if !candidates.contains(&type_id) {
                    candidates.push(type_id);
                }
            }
        }
        (candidates.len() == 1).then(|| candidates[0])
    }

    pub(in crate::resolve) fn protocol_method_returns_void(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> bool {
        if let Some(signature) = self.std_protocol_signature(receiver, protocol, method) {
            return self.is_void_type(signature.return_type);
        }
        let Some(contracts) = self.protocol_method_contracts(receiver, protocol, method) else {
            return false;
        };
        let substitutions = self.protocol_receiver_substitutions(receiver);
        contracts.iter().all(|contract| {
            contract
                .return_type
                .as_ref()
                .and_then(|type_node| {
                    self.static_type_for_annotation_inner(
                        type_node,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
                .is_some_and(|type_id| matches!(self.types.get(type_id), Some(StaticType::Void)))
        })
    }
}
