use super::*;
use crate::providers::Op;

impl Module {
    async fn despawn_model(&self, player: &ModelInstance, env: &Env) -> Eval<()> {
        if let Some(model) = player.character_model() {
            self.deliver_filtered(
                engine::Operation::CharacterRemoving,
                &Value::Engine(player.clone()),
                &[Value::Engine(model.clone())],
                env,
            )
            .await?;
            if player.character_model().as_ref() == Some(&model) {
                player.set_character(None);
                self.destroy_tree(&model, env).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn provider_op(
        &self,
        op: Op,
        args: &[Value],
        env: &Env,
        span: Span,
    ) -> Eval<Value> {
        use Op::*;
        use Value::*;
        match (op, args) {
            (Press | Release | Move | Blur | Focus | Detach, _) => {
                self.dispatch_input(op, args, env).await?;
            }
            (Advance, [Number(seconds)]) => {
                let mut services = self.model_services.borrow_mut();
                let next = services.clock_seconds + seconds;
                if *seconds < 0.0 || !next.is_finite() {
                    return Err(error("E0301", span, "invalid clock advance").into());
                }
                services.clock_seconds = next;
            }
            (Simulate | Loading, [Int(id)]) => {
                if self
                    .model_players
                    .borrow()
                    .iter()
                    .any(|p| p.model_user_id() == Some(*id))
                {
                    return Err(error("E0301", span, "duplicate simulated user").into());
                }
                let player = ModelInstance::player(&format!("Player{id}"), *id);
                player.set_connected(op == Simulate);
                self.model_players.borrow_mut().push(player.clone());
                self.deliver_model_player(ModelPlayerEvent::Added, player.clone(), env)
                    .await?;
                return Ok(Engine(player));
            }
            (Connect, [Engine(player)]) => {
                if !self.model_players.borrow().contains(player) {
                    return Err(error("E0301", span, "simulated player has left").into());
                }
                if player.set_connected(true) {
                    self.deliver_filtered(engine::Operation::PresenceChanged, &args[0], &[], env)
                        .await?;
                }
            }
            (Despawn, [Engine(player)]) => self.despawn_model(player, env).await?,
            (Leave, [Engine(player)]) => {
                if let Some(i) = {
                    let list = self.model_players.borrow();
                    list.iter().position(|p| p == player)
                } {
                    // Both removal notifications run while the player is still
                    // in Players, even if the device never finished loading.
                    self.despawn_model(player, env).await?;
                    self.deliver_model_player(ModelPlayerEvent::Removing, player.clone(), env)
                        .await?;
                    self.model_players.borrow_mut().remove(i);
                    player.set_connected(false);
                }
            }
            (Respawn, [Engine(player)]) => {
                if !self.model_players.borrow().contains(player) {
                    return Err(error("E0301", span, "simulated player has left").into());
                }
                self.despawn_model(player, env).await?;
                let model = ModelInstance::new("Model", "Character", vec![], false, false);
                let Engine(workspace) = self.model_operation(
                    engine::Operation::Workspace,
                    &[],
                    Type::Engine(HandleClass::Instance),
                    span,
                )?
                else {
                    unreachable!()
                };
                model.set_parent(Some(&workspace));
                player.set_character(Some(model.clone()));
                self.deliver_filtered(
                    engine::Operation::CharacterAdded,
                    &args[0],
                    &[Engine(model.clone())],
                    env,
                )
                .await?;
                return Ok(Engine(model));
            }
            (SetPass, [Int(user), Int(pass), Bool(owned)]) => {
                self.set_model_game_pass(*user, *pass, *owned);
            }
            (Deliver, [Int(user), Int(product), String(id), Int(spent)]) => {
                if *user <= 0 || *product <= 0 || id.is_empty() || id.len() > 128 || *spent < 0 {
                    return Ok(Bool(false));
                }
                return self.deliver_receipt(args, env).await;
            }
            (Prompts, []) => {
                return Ok(Int(
                    self.model_services.borrow().purchase_prompts.len() as i64
                ))
            }
            (Writes, []) => return Ok(Int(self.model_services.borrow().faults.writes)),
            (Associated, [String(name), String(key), Int(id)]) => {
                return Ok(Bool(
                    self.model_services
                        .borrow()
                        .user_ids
                        .get(&(name.clone(), key.clone()))
                        .is_some_and(|ids| ids.contains(id)),
                ))
            }
            (Stale, [String(text)]) => {
                self.model_services.borrow_mut().faults.stale = Some(text.clone())
            }
            (Conflict, [String(text)]) => {
                self.model_services.borrow_mut().faults.conflict = Some(text.clone())
            }
            (FailRead, []) => self.model_services.borrow_mut().faults.fail_read = true,
            (FailWrite, []) => self.model_services.borrow_mut().faults.fail_write = true,
            (LoseReply, []) => self.model_services.borrow_mut().faults.lose_reply = true,
            _ => unreachable!("checked provider arguments"),
        }
        Ok(Unit)
    }
}
